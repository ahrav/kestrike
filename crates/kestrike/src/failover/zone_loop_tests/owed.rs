//! ABANDON-OWED in `zone_loop::replace`: while the loop keeps the entry of its own abandon, its step sends the
//! receipt's move for the retired volume. A loop with no entry reads the same records as a rejection.

use std::ops::Range;

use crate::failover::attachments::InstanceId;
use crate::failover::flip::FlipRefusal;
use crate::failover::loss::{CreateError, Health, Phase, Receipt, Request, SettleError};
use crate::failover::reconcile::{
    OperatorRelease, ReconcileError, Reconciler, Retired, StandbyGate,
};
use crate::failover::records::{
    CodecError, LayoutRefusal, ShardRecord, SuccessorRule, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::retire::{Retirement, Role, Stale, Target, Trigger};
use crate::failover::zone_loop::actuate::{Discard, Reason, Verdict};
use crate::failover::zone_loop::directory::ShardEntry;
use crate::failover::zone_loop::plan::{Survey, pending};
use crate::failover::zone_loop::replace::{OWED_MAX, Owing, Replaced};
use crate::failover::zone_loop::sources::Unreachable;
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{
    Key, Outcome as Written, Refusal, Regression, Store, StoreError, Tracked, Write,
};

use super::actuate::{
    Cell, plant_record, plant_shard, plant_stored, reconciler_client, relist, shard,
};
use super::config::config_of;
use super::directory::instance;
use super::observe::{error, in_use};
use super::replace::{
    FENCE_TICKS, attach_requests, attached, fail_next_write_to, lost_zone, named, open_with, peer,
    receipt, record_of, recorded, warning,
};
use super::spend::foreign_instance;
use super::turns::{replace_marked, replace_of};
use super::world::Event;

type Stepped = Option<(Verdict, Option<Replaced>)>;

/// One tick's verdict and effect of the shard's `Replace` step, `None` on a tick whose plan holds no such step.
fn step_of(cell: &mut Cell, number: u32) -> Stepped {
    let (_, outcomes) = cell.tick();
    replace_of(&outcomes, number).map(|step| (step.verdict, step.replaced))
}

fn versions(cell: &Cell, key: Key) -> usize {
    cell.store().0.borrow().versions(&key).len()
}

/// `from` is the inclusive start index in the world's event log. A write to a key in the cell's `unwritten`
/// list returns unknown ahead of the log, so the result omits it.
fn writes(cell: &Cell, from: usize) -> Vec<Key> {
    let events = cell.fixture.world.events();
    let sent = events[from..].iter().filter_map(|seen| match seen {
        Event::Write(key) => Some(*key),
        _ => None,
    });
    sent.collect()
}

const UNKNOWN: Stepped = Some((Verdict::Wait(Reason::Unknown), None));
const ABANDONED: Stepped = Some((Verdict::Advance, Some(Replaced::Abandoned)));

/// Shard 1's abandon committed the replacement's retirement, and the receipt write returned unknown and
/// preserved attempt 1. The receipt holds `Phase::Created(replacement)`, and its key stays in `unwritten`.
fn retired_under_its_receipt() -> (Cell, VolumeId) {
    let (mut cell, _) = lost_zone();
    let replacement = recorded(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let key = Key::Replacement(shard(1));
    cell.faults.borrow_mut().unwritten.push(key);
    let mut retired = false;
    for _ in 0..40 {
        let step = step_of(&mut cell, 1);
        retired = record_of(&cell, replacement).state == VolumeState::Retired;
        if retired {
            assert_eq!(step, UNKNOWN, "the receipt's write returns unknown");
            break;
        }
    }
    assert!(retired, "the lost replacement's retirement commits");
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
    (cell, replacement)
}

fn standing(cell: &Cell, replacement: VolumeId) -> (usize, usize, bool, usize) {
    (
        versions(cell, Key::Volume(replacement)),
        versions(cell, Key::Shard(shard(1))),
        cell.shard(1).spare.is_some(),
        attach_requests(cell, replacement),
    )
}

/// The retired replacement lists `in_use` while the receipt key stays in `unwritten`. Each step returns unknown
/// with an empty write log: the receipt write is its only write, and `standing` keeps its value. The first
/// receipt write that commits opens attempt 2.
#[test]
fn an_abandon_whose_receipt_write_failed_ends_the_receipt_once_the_volume_reads_not_lost() {
    let (mut cell, replacement) = retired_under_its_receipt();
    cell.fixture.waiting = true;
    cell.fixture.world.volume(replacement, in_use());
    let before = standing(&cell, replacement);
    for tick in 0..4 {
        let from = cell.fixture.world.events().len();
        assert_eq!(step_of(&mut cell, 1), UNKNOWN, "tick {tick}");
        let health = cell.zone.volumes.health(replacement, cell.zone.ticks);
        assert_ne!(health, Some(Health::Lost), "tick {tick}");
        assert_eq!(writes(&cell, from), [], "tick {tick}");
        assert_eq!(standing(&cell, replacement), before, "tick {tick}");
    }
    cell.faults.borrow_mut().unwritten.clear();
    let from = cell.fixture.world.events().len();
    assert_eq!(step_of(&mut cell, 1), ABANDONED);
    assert_eq!(writes(&cell, from), [Key::Replacement(shard(1))]);
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((2, Phase::Open)));
    assert_eq!(standing(&cell, replacement), before);
    assert!(cell.zone.owed.is_empty());
}

#[test]
fn an_owed_abandon_runs_on_a_tick_whose_overdue_detach_of_the_owner_alarms_fence() {
    use crate::failover::records::EventKind;
    use crate::failover::zone_loop::plan::Step;
    use crate::failover::zone_loop::reclaim::Sent;
    let (mut cell, replacement) = retired_under_its_receipt();
    cell.fixture.world.volume(replacement, in_use());
    let record = cell.shard(1);
    let owner = record.owner;
    plant_record(&cell, record.active, |held| {
        let entry = held.events.iter_mut().find(|entry| entry.host == owner);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(owner.get())));
    });
    let (seq, _) = record_of(&cell, record.active).latest(owner).unwrap();
    let wait = (shard(1), Target::of(&record), record.active, seq);
    let sent = Sent {
        at_us: 0,
        returned_us: Some(0),
        undated: false,
    };
    cell.now_us += cell.bounds.fence_us();
    cell.zone.deposing.insert(wait, sent);
    cell.faults.borrow_mut().unwritten.clear();
    let (_, outcomes) = cell.tick();
    let fence = Verdict::Alarm(Reason::Fence);
    let detach = |of: &&crate::failover::zone_loop::actuate::Outcome| {
        matches!(of.step, Step::Detach { host, .. } if host == owner) && of.verdict == fence
    };
    assert!(outcomes.iter().any(|of| detach(&of)), "{outcomes:?}");
    let step = replace_of(&outcomes, 1).map(|step| (step.verdict, step.replaced));
    assert_eq!(step, ABANDONED, "{outcomes:?}");
}

/// A restarted loop starts with an empty `owed` and reads the receipt over the retired record as a rejection:
/// its step raises `Foreign`, the write log stays empty, and the receipt keeps attempt 1 for the operator. Once
/// the replacement lists `error` again, ABANDON-ENTRY settles the shard record, takes the witness and opens
/// attempt 2.
#[test]
fn a_restarted_loop_reads_the_receipt_over_a_retired_volume_as_a_rejection() {
    let (mut cell, replacement) = retired_under_its_receipt();
    cell.fixture.waiting = true;
    cell.fixture.world.volume(replacement, in_use());
    cell.faults.borrow_mut().unwritten.clear();
    cell.restart();
    assert!(cell.zone.owed.is_empty());
    let before = standing(&cell, replacement);
    waits_for_the_operator(&mut cell, replacement, 40);
    assert_eq!(standing(&cell, replacement), before);
    cell.fixture.world.volume(replacement, error());
    let mut moved = None;
    for _ in 0..40 {
        let from = cell.fixture.world.events().len();
        if step_of(&mut cell, 1) == ABANDONED {
            moved = Some(writes(&cell, from));
            break;
        }
    }
    let sent = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
    assert_eq!(moved.as_deref(), Some(&sent[..]));
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((2, Phase::Open)));
    assert_eq!(versions(&cell, Key::Volume(replacement)), before.0);
}

/// `OWED_MAX` witnesses stand under listed shards that hold no record. Shard 1's abandon of its second replacement
/// returns `Alarm(Owed)` with an empty write log: the replacement's record stays short of retired, the receipt
/// keeps attempt 2, and `owed` keeps every witness. With one witness removed, the abandon retires the
/// replacement and opens attempt 3.
#[test]
fn at_the_bound_an_abandon_refuses_ahead_of_its_writes_and_keeps_every_witness() {
    let (mut cell, _) = lost_zone();
    cell.fixture.waiting = true;
    let first = recorded(&mut cell);
    cell.fixture.world.volume(first, error());
    let abandons = (0..40).any(|_| step_of(&mut cell, 1) == ABANDONED);
    assert!(abandons, "the first replacement is abandoned");
    let second = recorded(&mut cell);
    assert_ne!(second, first);
    let beside = witnessed_beside(&mut cell, first, 0..OWED_MAX);
    cell.fixture.world.volume(second, error());
    let refused = Some((Verdict::Alarm(Reason::Owed), None));
    let mut refusal = None;
    for _ in 0..40 {
        let from = cell.fixture.world.events().len();
        if step_of(&mut cell, 1) == refused {
            refusal = Some(writes(&cell, from));
            break;
        }
    }
    assert_eq!(refusal.as_deref(), Some(&[][..]));
    assert!(record_of(&cell, second).state < VolumeState::Retired);
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((2, Phase::Created(second))));
    assert_eq!(cell.zone.owed.len(), OWED_MAX);
    assert_eq!(witnessed(&cell, &beside), OWED_MAX);
    assert!(cell.zone.owed.remove(&beside[0].0).is_some());
    assert_eq!(step_of(&mut cell, 1), ABANDONED);
    assert_eq!(record_of(&cell, second).state, VolumeState::Retired);
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((3, Phase::Open)));
    assert_eq!(cell.zone.owed.len(), OWED_MAX - 1);
    assert_eq!(witnessed(&cell, &beside[1..]), OWED_MAX - 1);
}

/// Another reconciler moves the receipt to attempt 2 while the loop keeps the witness. The loop's next
/// actuation reads the receipt at `Phase::Open`, drops the witness and leaves the receipt at attempt 2.
#[test]
fn a_receipt_another_reconciler_moved_ends_the_owed_write() {
    let (mut cell, replacement) = retired_under_its_receipt();
    assert!(cell.zone.owed.contains_key(&shard(1)));
    let observed = receipt(&cell, 1).unwrap();
    let request = rejection(&cell, replacement);
    let mut other = peer(&cell);
    let retired = other.retire_spare(shard(1), &request).unwrap();
    let gate = StandbyGate::qualified();
    let moved = other.abandon(&gate, shard(1), &observed, &retired, 0);
    assert_eq!(moved.unwrap().value().attempt, 2);
    cell.faults.borrow_mut().unwritten.clear();
    let settled = versions(&cell, Key::Shard(shard(1)));
    cell.tick();
    assert!(cell.zone.owed.is_empty());
    assert_eq!(versions(&cell, Key::Shard(shard(1))), settled);
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((2, Phase::Open)));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alternates {
    Attachment,
    Health,
}

/// WRITE-YIELD at `writes_per_tick = 1`: shard 1's owed receipt write fails on every tick while the row of its
/// retired replacement alternates, by a foreign attachment or by its health. The step's mark stands across
/// the alternation, so shard 2's replacement takes the tick's write and flips within twelve ticks.
#[test]
fn a_failing_owed_write_yields_its_write_while_its_volume_s_row_alternates() {
    for alternates in [Alternates::Attachment, Alternates::Health] {
        let (mut cell, before) = two_shards_at_one_write();
        let layout = cell.bounds.config().replacement;
        open_with(&mut cell, &before[0], layout, true);
        cell.fixture.world.volume(before[0].active, error());
        let replacement = attached(&mut cell);
        cell.fixture.world.volume(replacement, error());
        let failing = Key::Replacement(shard(1));
        cell.faults.borrow_mut().unwritten.push(failing);
        let owed = (0..40).any(|_| {
            cell.tick();
            cell.zone.owed.contains_key(&shard(1))
        });
        assert!(owed, "{alternates:?}: the abandon keeps its witness");
        open_with(&mut cell, &before[1], layout, true);
        cell.fixture.world.volume(before[1].active, error());
        let mut advanced = 0;
        let flipped = before[1].generation.get() + 1;
        for tick in 0..12 + FENCE_TICKS {
            if cell.shard(2).generation.get() == flipped {
                break;
            }
            let even = tick % 2 == 0;
            let world = &mut cell.fixture.world;
            world.detach(replacement, foreign_instance());
            match alternates {
                Alternates::Attachment if even => world.attach(replacement, foreign_instance()),
                Alternates::Attachment => {}
                Alternates::Health if even => world.volume(replacement, in_use()),
                Alternates::Health => world.volume(replacement, error()),
            }
            let (_, outcomes) = cell.tick();
            let second = replace_of(&outcomes, 2);
            advanced += usize::from(second.is_some_and(|step| step.verdict == Verdict::Advance));
            assert!(cell.zone.owed.contains_key(&shard(1)), "{alternates:?}");
        }
        assert!(advanced >= 5, "{alternates:?}: {advanced} advances");
        assert_eq!(cell.shard(2).generation.get(), flipped, "{alternates:?}");
        let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
        assert_eq!(
            kept,
            Some((1, Phase::Created(replacement))),
            "{alternates:?}"
        );
    }
}

/// The directory omits shard 1 while the loop owes its abandon. The next actuation ends the entry, and after the
/// shard's return the step reads the receipt over the retired record as a rejection: `Foreign`, an empty write
/// log, attempt 1.
#[test]
fn an_omitted_shard_s_owed_abandon_ends_and_its_receipt_reads_as_a_rejection_on_its_return() {
    let (mut cell, replacement) = retired_under_its_receipt();
    cell.fixture.waiting = true;
    cell.fixture.world.volume(replacement, in_use());
    cell.faults.borrow_mut().unwritten.clear();
    let listed = cell.fixture.listing.clone().unwrap().shards;
    relist(&mut cell, |shards| {
        shards.retain(|entry| entry.shard != shard(1))
    });
    let settled = versions(&cell, Key::Shard(shard(1)));
    cell.tick();
    assert!(cell.zone.owed.is_empty());
    assert_eq!(versions(&cell, Key::Shard(shard(1))), settled);
    relist(&mut cell, |shards| *shards = listed);
    waits_for_the_operator(&mut cell, replacement, 40);
}

/// The abandon's retired-state write commits and its settling shard write returns unknown, so the retirement
/// returns an error and the loop keeps the entry with no witness. The replacement then lists `in_use`. The next
/// step reads the record retired, settles the shard record, takes the witness and opens attempt 2.
#[test]
fn a_retirement_that_fails_behind_its_committed_state_write_is_resumed_by_the_retired_record() {
    let (mut cell, _) = lost_zone();
    let replacement = recorded(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let mut retired = false;
    for _ in 0..40 {
        let behind = Some(Key::Volume(replacement));
        fail_next_write_to(&cell, Key::Shard(shard(1)), behind);
        let step = step_of(&mut cell, 1);
        retired = record_of(&cell, replacement).state == VolumeState::Retired;
        if retired {
            assert_eq!(step, UNKNOWN, "the settling write returns unknown");
            break;
        }
    }
    assert!(retired, "the retired-state write commits");
    *cell.hook.borrow_mut() = None;
    *cell.after.borrow_mut() = None;
    cell.faults.borrow_mut().at = None;
    let witnessed = cell
        .zone
        .owed
        .get(&shard(1))
        .map(|owing| owing.retired.is_some());
    assert_eq!(witnessed, Some(false));
    cell.fixture.world.volume(replacement, in_use());
    let written = versions(&cell, Key::Volume(replacement));
    let from = cell.fixture.world.events().len();
    assert_eq!(step_of(&mut cell, 1), ABANDONED);
    let sent = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
    assert_eq!(writes(&cell, from), sent);
    assert_eq!(versions(&cell, Key::Volume(replacement)), written);
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((2, Phase::Open)));
    assert!(cell.zone.owed.is_empty());
}

/// The abandon's retired-state write returns unknown and commits nothing, and the replacement then lists
/// `in_use`. The next step reads the record short of retired, ends the entry and sends no retirement: the
/// record stays short of retired and the receipt keeps attempt 1.
#[test]
fn a_retirement_that_committed_nothing_ends_its_entry_once_the_record_reads_short_of_retired() {
    let (mut cell, _) = lost_zone();
    let replacement = recorded(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let unknown = answers(&cell, Arm::Timeout { commit: false });
    assert_eq!(retiring(&mut cell, replacement, unknown), UNKNOWN);
    assert!(cell.zone.owed.contains_key(&shard(1)));
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    cell.fixture.world.volume(replacement, in_use());
    for _ in 0..4 {
        cell.tick();
        assert!(cell.zone.owed.is_empty());
        assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    }
    assert_eq!(receipt(&cell, 1).map(|held| held.attempt), Some(1));
}

/// An entry stands for one receipt attempt. A stored receipt at attempt 2 that records the same retired volume
/// ends the entry of attempt 1, and the step takes the rejection path: `Foreign`, an empty write log, and the
/// receipt as stored.
#[test]
fn an_entry_of_one_attempt_leaves_a_later_attempt_over_its_volume_to_the_rejection_path() {
    let (mut cell, replacement) = retired_under_its_receipt();
    cell.fixture.waiting = true;
    let held = receipt(&cell, 1).unwrap();
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
    let later = Receipt { attempt: 2, ..held };
    client.replace(&read, later).unwrap();
    cell.faults.borrow_mut().unwritten.clear();
    cell.fixture.world.volume(replacement, in_use());
    let foreign = Some((Verdict::Alarm(Reason::Foreign), None));
    let mut alarms = 0;
    for tick in 0..6 {
        let from = cell.fixture.world.events().len();
        let step = step_of(&mut cell, 1);
        alarms += usize::from(step == foreign);
        assert_eq!(writes(&cell, from), [], "tick {tick}: {step:?}");
        assert!(cell.zone.owed.is_empty(), "tick {tick}");
    }
    assert!(alarms >= 3, "{alarms} alarms");
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((2, Phase::Created(replacement))));
}

/// `Owing::fits` holds for a receipt of the entry's request and attempt that records the entry's volume as
/// created, whatever its hold and release read, and for no receipt that differs in one of the three.
#[test]
fn an_entry_fits_the_receipt_of_its_request_its_attempt_and_its_created_volume_alone() {
    let (cell, replacement) = retired_under_its_receipt();
    let held = receipt(&cell, 1).unwrap();
    assert_eq!(held.phase, Phase::Created(replacement));
    let owing = cell.zone.owed.get(&shard(1)).unwrap();
    let generation = ShardGeneration::new(held.request.generation.get() + 1).unwrap();
    let request = Request {
        generation,
        ..held.request
    };
    let other = Phase::Created(cell.shard(2).active);
    let changed = |change: &dyn Fn(&mut Receipt)| {
        let mut stored = held.clone();
        change(&mut stored);
        stored
    };
    let fitting = [
        held.clone(),
        changed(&|stored| stored.held = true),
        changed(&|stored| stored.released = true),
    ];
    let differing = [
        changed(&|stored| stored.request = request),
        changed(&|stored| stored.attempt = 2),
        changed(&|stored| stored.phase = other),
        changed(&|stored| stored.phase = Phase::Open),
        changed(&|stored| stored.phase = Phase::Issued),
    ];
    for stored in &fitting {
        assert!(owing.fits(stored), "{stored:?}");
    }
    for stored in &differing {
        assert!(!owing.fits(stored), "{stored:?}");
    }
}

/// What stands between the survey and the owed step's read of the receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Since {
    Unchanged,
    Moved,
    Unread,
}

#[test]
fn an_owed_step_that_its_receipt_read_stops_leaves_the_tick_s_write_to_the_next_shard() {
    let mut rows = Vec::new();
    for since in [Since::Unchanged, Since::Moved, Since::Unread] {
        let (mut cell, before) = two_shards_at_one_write();
        let layout = cell.bounds.config().replacement;
        open_with(&mut cell, &before[0], layout, true);
        cell.fixture.world.volume(before[0].active, error());
        let replacement = attached(&mut cell);
        cell.fixture.world.volume(replacement, error());
        let key = Key::Replacement(shard(1));
        cell.faults.borrow_mut().unwritten.push(key);
        open_with(&mut cell, &before[1], layout, true);
        cell.fixture.world.volume(before[1].active, error());
        let mut starved = None;
        for _ in 0..40 {
            let (_, outcomes) = cell.tick();
            if cell.zone.owed.contains_key(&shard(1)) {
                starved = replace_of(&outcomes, 2).map(|step| step.verdict);
                break;
            }
        }
        let budget = Verdict::Wait(Reason::Budget);
        assert_eq!(starved, Some(budget), "{since:?}: shard 2 is due a write");
        let observed = receipt(&cell, 1).unwrap();
        let survey = cell.survey();
        match since {
            Since::Unchanged => {}
            Since::Moved => {
                let request = rejection(&cell, replacement);
                let mut other = peer(&cell);
                let retired = other.retire_spare(shard(1), &request).unwrap();
                let gate = StandbyGate::qualified();
                let moved = other.abandon(&gate, shard(1), &observed, &retired, 0);
                assert_eq!(moved.unwrap().value().attempt, 2);
            }
            Since::Unread => cell.faults.borrow_mut().unread = Some(key),
        }
        let from = cell.fixture.world.events().len();
        let outcomes = cell.actuate(&survey);
        cell.faults.borrow_mut().unread = None;
        cell.after_actuate();
        let step = |number| replace_of(&outcomes, number).map(|step| (step.verdict, step.replaced));
        let owing = cell.zone.owed.get(&shard(1));
        let witnessed = owing.map(|owing| owing.retired.is_some());
        let sent = writes(&cell, from).len();
        let marks = cell.zone.tried.len();
        rows.push((since, step(1), step(2), (sent, marks), witnessed));
        if since == Since::Moved {
            let settled = versions(&cell, Key::Shard(shard(1)));
            cell.tick();
            assert!(cell.zone.owed.is_empty());
            assert_eq!(versions(&cell, Key::Shard(shard(1))), settled);
            let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
            assert_eq!(next, Some((2, Phase::Open)));
        }
    }
    let recorded = Some((Verdict::Advance, Some(Replaced::Recorded)));
    let stopped = |reason| Some((Verdict::Wait(reason), None));
    let kept = Some(true);
    let wanted = [
        (
            Since::Unchanged,
            stopped(Reason::Budget),
            recorded,
            (1, 1),
            kept,
        ),
        (Since::Moved, stopped(Reason::Moved), recorded, (1, 1), kept),
        (
            Since::Unread,
            stopped(Reason::Store),
            recorded,
            (1, 1),
            kept,
        ),
    ];
    assert_eq!(rows, wanted);
}

/// An attempt at `u32::MAX` has no successor. A stored receipt at that attempt whose created volume reads lost
/// on a complete loss run raises `Attempts` on each tick with an empty write log: the step takes no write and
/// leaves no mark, the volume's record stays short of retired, the loop keeps no entry, and the receipt stands
/// as stored. The attempt below it is abandoned: the volume is retired and the receipt opens attempt `u32::MAX`.
#[test]
fn an_abandon_of_the_last_attempt_raises_attempts_ahead_of_its_spend_and_its_writes() {
    for attempt in [u32::MAX - 1, u32::MAX] {
        let (mut cell, _) = lost_zone();
        cell.fixture.waiting = true;
        let replacement = recorded(&mut cell);
        let held = receipt(&cell, 1).unwrap();
        let mut client = reconciler_client(cell.store());
        let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
        let stored = Receipt { attempt, ..held };
        client.replace(&read, stored).unwrap();
        cell.fixture.world.volume(replacement, error());
        let written = versions(&cell, Key::Volume(replacement));
        let exhausted = Some((Verdict::Alarm(Reason::Attempts), None));
        let mut steps = Vec::new();
        for tick in 0..40 {
            let from = cell.fixture.world.events().len();
            let step = step_of(&mut cell, 1);
            if step == ABANDONED {
                steps.push(step);
                break;
            }
            assert_eq!(writes(&cell, from), [], "attempt {attempt} tick {tick}");
            assert!(cell.zone.tried.is_empty(), "attempt {attempt} tick {tick}");
            steps.extend((step == exhausted).then_some(step));
        }
        let state = record_of(&cell, replacement).state;
        let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
        assert!(cell.zone.owed.is_empty(), "attempt {attempt}");
        if attempt < u32::MAX {
            assert_eq!(steps, [ABANDONED], "attempt {attempt}");
            assert_eq!(state, VolumeState::Retired);
            assert_eq!(kept, Some((u32::MAX, Phase::Open)));
            continue;
        }
        assert!(steps.len() >= 20, "{} alarms", steps.len());
        assert!(steps.iter().all(|step| *step == exhausted));
        assert!(state < VolumeState::Retired);
        assert_eq!(versions(&cell, Key::Volume(replacement)), written);
        assert_eq!(kept, Some((u32::MAX, Phase::Created(replacement))));
    }
}

/// Ticks until the loop sends a write of `replacement`'s record, which `then` runs ahead of, and returns that
/// tick's `Replace` step of shard 1. The abandon's retired-state write is the loop's first write of a recorded
/// replacement that lists `error`.
fn retiring(cell: &mut Cell, replacement: VolumeId, then: Box<dyn FnOnce()>) -> Stepped {
    writing(cell, Key::Volume(replacement), then)
}

/// `then` runs before the loop's first write of `key`. `writing` ticks until that write and returns shard 1's
/// `Replace` step from that tick.
fn writing(cell: &mut Cell, key: Key, then: Box<dyn FnOnce()>) -> Stepped {
    *cell.hook.borrow_mut() = Some((key, then));
    for _ in 0..40 {
        let step = step_of(cell, 1);
        if cell.hook.borrow().is_none() {
            cell.faults.borrow_mut().at = None;
            return step;
        }
    }
    panic!("no write of {key:?} within 40 ticks");
}

/// A hook that gives the loop's next store write the reply of `arm`; the loop keeps running behind it.
fn answers(cell: &Cell, arm: Arm) -> Box<dyn FnOnce()> {
    let faults = cell.faults.clone();
    Box::new(move || {
        let mut faults = faults.borrow_mut();
        faults.survives = true;
        faults.at = Some((faults.effects(), arm));
    })
}

/// The retirement another reconciler's rejection of `replacement` makes.
fn rejection(cell: &Cell, replacement: VolumeId) -> Retirement {
    let target = Target::of(&cell.shard(1));
    Retirement::new(
        shard(1),
        replacement,
        Role::Spare,
        target,
        Trigger::VolumeState,
    )
    .unwrap()
}

fn witnessed_beside(
    cell: &mut Cell,
    first: VolumeId,
    numbers: Range<usize>,
) -> Vec<(Shard, Owing)> {
    let (record, retired) = (cell.shard(1), record_of(cell, first));
    assert_eq!(retired.state, VolumeState::Retired);
    let held = receipt(cell, 1).unwrap();
    let mut scratch = Shared::new();
    let mut create = |key: Key, value: Vec<u8>| {
        let written = scratch.write(&key, &Write::Create(value));
        assert!(matches!(written, Written::Committed(_)), "{written:?}");
    };
    let mut requests = Vec::new();
    for number in numbers {
        let number = u32::try_from(number).unwrap();
        let own = shard(100 + number);
        let volume = VolumeId::new(&format!("vol-{:04x}", 0x1000 + number)).unwrap();
        let planted = ShardRecord {
            shard: own,
            spare: None,
            ..record
        };
        let key = Key::Shard(own);
        create(key, planted.encoded(&key).unwrap());
        let key = Key::Volume(volume);
        let stored = VolumeRecord {
            volume,
            shard: Some(own),
            ..retired.clone()
        };
        create(key, stored.encoded(&key).unwrap());
        let target = Target::of(&planted);
        let request =
            Retirement::new(own, volume, Role::Spare, target, Trigger::VolumeState).unwrap();
        requests.push((own, request, 1 + number % 2));
    }
    let mut minter = Reconciler::new(reconciler_client(&scratch));
    let mut beside = Vec::new();
    for (own, request, attempt) in &requests {
        let mut entry = || Owing {
            request: Request {
                shard: *own,
                ..held.request
            },
            attempt: *attempt,
            volume: request.volume,
            retired: Some(minter.retire_spare(*own, request).unwrap()),
        };
        assert!(cell.zone.owed.insert(*own, entry()).is_none());
        beside.push((*own, entry()));
    }
    relist(cell, |shards| {
        let listed = shards[0];
        shards.extend(
            requests
                .iter()
                .map(|&(shard, ..)| ShardEntry { shard, ..listed }),
        );
    });
    beside
}

fn witnessed(cell: &Cell, beside: &[(Shard, Owing)]) -> usize {
    fn fields(owing: &Owing) -> (Request, u32, VolumeId, Option<&Retired>) {
        let Owing {
            request,
            attempt,
            volume,
            retired,
        } = owing;
        (*request, *attempt, *volume, retired.as_ref())
    }
    let holds = |(shard, kept): &&(Shard, Owing)| {
        let owing = cell.zone.owed.get(shard);
        owing.is_some_and(|owing| fields(owing) == fields(kept))
    };
    beside.iter().filter(holds).count()
}

/// Over `ticks` ticks the loop reads shard 1's receipt over the retired `replacement` as a rejection: it keeps
/// no entry, sends no write, raises `Foreign` on half of the ticks or more, and the receipt keeps attempt 1 at
/// the version it held.
fn waits_for_the_operator(cell: &mut Cell, replacement: VolumeId, ticks: usize) {
    assert_eq!(record_of(cell, replacement).state, VolumeState::Retired);
    let stored = versions(cell, Key::Replacement(shard(1)));
    let foreign = Some((Verdict::Alarm(Reason::Foreign), None));
    let mut alarms = 0;
    for tick in 0..ticks {
        let from = cell.fixture.world.events().len();
        let step = step_of(cell, 1);
        alarms += usize::from(step == foreign);
        assert_eq!(writes(cell, from), [], "tick {tick}: {step:?}");
        assert!(cell.zone.owed.is_empty(), "tick {tick}");
    }
    assert!(alarms >= ticks / 2, "{alarms} alarms");
    let kept = receipt(cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
    assert_eq!(versions(cell, Key::Replacement(shard(1))), stored);
}

/// WRITE-YIELD at `writes_per_tick = 1`: the retired-state write of shard 1's abandon returns unknown and commits
/// nothing on every tick. Each survey reads the record short of retired and ends the entry the failed call left,
/// so the step's mark stands on the lost volume's health and the step runs behind shard 2's on every tick.
/// The mark outlasts each change of the replacement's attachment between two surveys: the stage of a lost
/// volume reads `landed` as `None`, because `ZoneLoop::replace` selects `abandon` on `Health::Lost` alone.
/// Shard 2's replacement waits `Budget` on no tick and flips, and the failing retirement takes the writes that
/// shard 2 leaves.
#[test]
fn a_retirement_that_commits_nothing_keeps_yielding_to_another_shard_s_ready_write() {
    let (mut cell, before) = two_shards_at_one_write();
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[0], layout, true);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = attached(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let failing = Key::Volume(replacement);
    cell.faults.borrow_mut().unwritten.push(failing);
    let owed = (0..40).any(|_| {
        cell.tick();
        cell.zone.owed.contains_key(&shard(1))
    });
    assert!(owed, "the abandon spends its write");
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let budget = Some(Verdict::Wait(Reason::Budget));
    let unknown = Some(Verdict::Wait(Reason::Unknown));
    let own = instance(record_of(&cell, replacement).events[0].host.get());
    let mut turns = Vec::new();
    let flipped = before[1].generation.get() + 1;
    for tick in 0..16 + FENCE_TICKS {
        if cell.shard(2).generation.get() == flipped {
            break;
        }
        let world = &mut cell.fixture.world;
        world.detach(replacement, own);
        if tick % 2 == 1 {
            world.attach(replacement, own);
        }
        let (_, outcomes) = cell.tick();
        let health = cell.zone.volumes.health(replacement, cell.zone.ticks);
        assert_eq!(health, Some(Health::Lost), "tick {tick}");
        let verdict = |number| replace_of(&outcomes, number).map(|step| step.verdict);
        turns.push((verdict(1), verdict(2)));
        assert!(replace_marked(&cell, 1), "tick {tick}: {turns:?}");
    }
    let starved = turns.iter().filter(|(_, second)| *second == budget);
    assert_eq!(starved.count(), 0, "{turns:?}");
    let failed = turns.iter().filter(|(first, _)| *first == unknown);
    assert!(failed.count() >= 2, "{turns:?}");
    assert_eq!(cell.shard(2).generation.get(), flipped, "{turns:?}");
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
}

/// A designated zone of two shards at one write a tick, with each shard's record as the zone holds it.
fn two_shards_at_one_write() -> (Cell, [ShardRecord; 2]) {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    (cell, before)
}

/// One tick's verdicts of the `Replace` steps of shards 1 and 2, whether shard 1's step holds its mark behind the
/// tick, and the health the loop's listing memory then gives the replacement.
type Turn = ([Option<Verdict>; 2], bool, Option<Health>);

/// Runs one tick and returns its [`Turn`] for shard 1's `replacement`.
fn turn(cell: &mut Cell, replacement: VolumeId) -> Turn {
    let (_, outcomes) = cell.tick();
    let verdict = |number| replace_of(&outcomes, number).map(|step| step.verdict);
    let health = cell.zone.volumes.health(replacement, cell.zone.ticks);
    ([verdict(1), verdict(2)], replace_marked(cell, 1), health)
}

/// No tick in either list of [`starved_and_unmarked`].
const NO_TICKS: [Vec<usize>; 2] = [Vec::new(), Vec::new()];

/// The ticks of `turns` on which shard 2's `Replace` step waits `Budget`, and the ticks behind which shard 1's
/// step holds no mark.
fn starved_and_unmarked(turns: &[Turn]) -> [Vec<usize>; 2] {
    let budget = Some(Verdict::Wait(Reason::Budget));
    let ticks = |wanted: &dyn Fn(&Turn) -> bool| {
        let found = turns.iter().enumerate().filter(|(_, turn)| wanted(turn));
        found.map(|(tick, _)| tick).collect::<Vec<_>>()
    };
    [
        ticks(&|(steps, ..)| steps[1] == budget),
        ticks(&|&(_, marked, _)| !marked),
    ]
}

/// WRITE-YIELD at `writes_per_tick = 1`: shard 1's record names its replacement spare, the replacement's record
/// reads retired, and every write of shard 1's record returns unknown. `ZoneLoop::replace` selects the spare's
/// retirement on the retired record its step reads, ahead of every attachment read, and each settling shard
/// write it sends returns unknown. The stage of a retired record reads `landed` as `None`, so the step's mark
/// stands while the spare's row alternates between its own instance and an empty attachment list, with the
/// spare available on every tick. On each tick shard 1's step fails that write or waits `Budget` behind an
/// advance of shard 2's replacement, which waits `Budget` on no tick and flips, and shard 1's record keeps the
/// spare.
#[test]
fn a_failing_retirement_of_a_retired_spare_keeps_yielding_while_the_spare_s_row_alternates() {
    let (mut cell, before) = two_shards_at_one_write();
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[0], layout, true);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = named(&mut cell);
    plant_record(&cell, replacement, |record| {
        record.state = VolumeState::Retired
    });
    let failing = Key::Shard(shard(1));
    cell.faults.borrow_mut().unwritten.push(failing);
    let marked = (0..40).any(|_| {
        cell.tick();
        replace_marked(&cell, 1)
    });
    assert!(marked, "the spare's retirement spends its write");
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let own = instance(record_of(&cell, replacement).events[0].host.get());
    let mut turns = Vec::new();
    let flipped = before[1].generation.get() + 1;
    for tick in 0..16 + FENCE_TICKS {
        if cell.shard(2).generation.get() == flipped {
            break;
        }
        let world = &mut cell.fixture.world;
        world.detach(replacement, own);
        if tick % 2 == 1 {
            world.attach(replacement, own);
        }
        turns.push(turn(&mut cell, replacement));
    }
    let available = |&(.., health): &Turn| health == Some(Health::Available);
    assert!(turns.iter().all(available), "{turns:?}");
    assert_eq!(starved_and_unmarked(&turns), NO_TICKS, "{turns:?}");
    let unknown = Some(Verdict::Wait(Reason::Unknown));
    let behind = [Some(Verdict::Wait(Reason::Budget)), Some(Verdict::Advance)];
    let yields = |(steps, ..): &Turn| steps[0] == unknown || *steps == behind;
    assert!(turns.iter().all(yields), "{turns:?}");
    let failed = turns.iter().filter(|(steps, ..)| steps[0] == unknown);
    assert!(failed.count() >= 2, "{turns:?}");
    assert_eq!(cell.shard(2).generation.get(), flipped, "{turns:?}");
    assert_eq!(
        cell.shard(1).spare.map(|(spare, _)| spare),
        Some(replacement)
    );
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
}

/// WRITE-YIELD at `writes_per_tick = 1`: shard 1's receipt records its replacement as created and stands unheld
/// and unreleased when shard 2's active volume reads in error, so the correlated hold is due until shard 2
/// flips, and every write of shard 1's receipt returns unknown. `ZoneLoop::replace` selects the latch ahead of
/// every read of the created volume, so the stage of a due hold reads `landed` and `health` as `None`, and the
/// step's mark stands while the replacement's row alternates, by its own attachment or by its health. On each
/// tick up to shard 2's flip the latch fails behind shard 2's step, which waits `Budget` on none of them, and
/// shard 1's receipt stays unheld at its attempt.
#[test]
fn a_failing_latch_keeps_yielding_while_its_created_volume_s_row_alternates() {
    for alternates in [Alternates::Attachment, Alternates::Health] {
        let (mut cell, before) = two_shards_at_one_write();
        let layout = cell.bounds.config().replacement;
        open_with(&mut cell, &before[0], layout, false);
        cell.fixture.world.volume(before[0].active, error());
        let replacement = attached(&mut cell);
        let failing = Key::Replacement(shard(1));
        cell.faults.borrow_mut().unwritten.push(failing);
        open_with(&mut cell, &before[1], layout, true);
        cell.fixture.world.volume(before[1].active, error());
        let marked = (0..40).any(|_| {
            cell.tick();
            replace_marked(&cell, 1)
        });
        assert!(marked, "{alternates:?}: the latch spends a write");
        let own = instance(record_of(&cell, replacement).events[0].host.get());
        let flipped = before[1].generation.get() + 1;
        let mut turns = Vec::new();
        for tick in 0..16 + FENCE_TICKS {
            if cell.shard(2).generation.get() == flipped {
                break;
            }
            let even = tick % 2 == 0;
            let world = &mut cell.fixture.world;
            match alternates {
                Alternates::Attachment if even => world.detach(replacement, own),
                Alternates::Attachment => world.attach(replacement, own),
                Alternates::Health if even => world.volume(replacement, warning()),
                Alternates::Health => world.volume(replacement, in_use()),
            }
            turns.push(turn(&mut cell, replacement));
        }
        let found = starved_and_unmarked(&turns);
        assert_eq!(found, NO_TICKS, "{alternates:?}: {turns:?}");
        assert!(turns.len() >= 4, "{alternates:?}: {turns:?}");
        assert_eq!(
            cell.shard(2).generation.get(),
            flipped,
            "{alternates:?}: {turns:?}"
        );
        let unknown = Some(Verdict::Wait(Reason::Unknown));
        let failed = turns.iter().filter(|(steps, ..)| steps[0] == unknown);
        assert_eq!(failed.count(), turns.len(), "{alternates:?}: {turns:?}");
        let reads = |wanted| turns.iter().any(|&(.., health)| health == Some(wanted));
        let read = (reads(Health::Available), reads(Health::Impaired));
        let impaired = alternates == Alternates::Health;
        assert_eq!(read, (true, impaired), "{alternates:?}: {turns:?}");
        let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase, held.held));
        assert_eq!(
            kept,
            Some((1, Phase::Created(replacement), false)),
            "{alternates:?}"
        );
    }
}

#[test]
fn a_failing_latch_keeps_yielding_while_its_shard_record_s_spare_slot_alternates() {
    let (mut cell, before) = two_shards_at_one_write();
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[0], layout, false);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = attached(&mut cell);
    let failing = Key::Replacement(shard(1));
    cell.faults.borrow_mut().unwritten.push(failing);
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let marked = (0..40).any(|_| {
        cell.tick();
        replace_marked(&cell, 1)
    });
    assert!(marked, "the latch spends a write");
    let host = record_of(&cell, replacement).events[0].host;
    let flipped = before[1].generation.get() + 1;
    let mut turns = Vec::new();
    for tick in 0..16 + FENCE_TICKS {
        if cell.shard(2).generation.get() == flipped {
            break;
        }
        let spare = (tick % 2 == 0).then_some((replacement, host));
        plant_shard(&cell, 1, |record| record.spare = spare);
        turns.push(turn(&mut cell, replacement));
    }
    assert_eq!(starved_and_unmarked(&turns), NO_TICKS, "{turns:?}");
    assert!(turns.len() >= 4, "{turns:?}");
    assert_eq!(cell.shard(2).generation.get(), flipped, "{turns:?}");
    let unknown = Some(Verdict::Wait(Reason::Unknown));
    let failed = turns.iter().filter(|(steps, ..)| steps[0] == unknown);
    assert_eq!(failed.count(), turns.len(), "{turns:?}");
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase, held.held));
    assert_eq!(kept, Some((1, Phase::Created(replacement), false)));
}

#[test]
fn a_failing_latch_keeps_yielding_while_its_shard_record_s_attempts_rise() {
    let (mut cell, before) = two_shards_at_one_write();
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[0], layout, false);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = attached(&mut cell);
    let failing = Key::Replacement(shard(1));
    cell.faults.borrow_mut().unwritten.push(failing);
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let marked = (0..40).any(|_| {
        cell.tick();
        replace_marked(&cell, 1)
    });
    assert!(marked, "the latch spends a write");
    let flipped = before[1].generation.get() + 1;
    let mut turns = Vec::new();
    for _ in 0..16 + FENCE_TICKS {
        if cell.shard(2).generation.get() == flipped {
            break;
        }
        plant_shard(&cell, 1, |record| record.attempts += 1);
        turns.push(turn(&mut cell, replacement));
    }
    assert_eq!(starved_and_unmarked(&turns), NO_TICKS, "{turns:?}");
    assert!(turns.len() >= 4, "{turns:?}");
    assert_eq!(cell.shard(2).generation.get(), flipped, "{turns:?}");
    let unknown = Some(Verdict::Wait(Reason::Unknown));
    let failed = turns.iter().filter(|(steps, ..)| steps[0] == unknown);
    assert_eq!(failed.count(), turns.len(), "{turns:?}");
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase, held.held));
    assert_eq!(kept, Some((1, Phase::Created(replacement), false)));
}

#[test]
fn a_failing_owed_write_keeps_yielding_while_its_shard_record_s_spare_slot_alternates() {
    let (mut cell, before) = two_shards_at_one_write();
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[0], layout, true);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = attached(&mut cell);
    let host = record_of(&cell, replacement).events[0].host;
    cell.fixture.world.volume(replacement, error());
    let failing = Key::Replacement(shard(1));
    cell.faults.borrow_mut().unwritten.push(failing);
    let witnessed = |cell: &Cell| {
        let owing = cell.zone.owed.get(&shard(1));
        owing.is_some_and(|owing| owing.retired.is_some())
    };
    let owed = (0..40).any(|_| {
        cell.tick();
        witnessed(&cell) && replace_marked(&cell, 1)
    });
    assert!(owed, "the abandon keeps its witness and its mark");
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let flipped = before[1].generation.get() + 1;
    let mut turns = Vec::new();
    for tick in 0..16 + FENCE_TICKS {
        if cell.shard(2).generation.get() == flipped {
            break;
        }
        let spare = (tick % 2 == 0).then_some((replacement, host));
        plant_shard(&cell, 1, |record| record.spare = spare);
        turns.push(turn(&mut cell, replacement));
    }
    assert_eq!(starved_and_unmarked(&turns), NO_TICKS, "{turns:?}");
    assert!(turns.len() >= 4, "{turns:?}");
    assert_eq!(cell.shard(2).generation.get(), flipped, "{turns:?}");
    assert!(witnessed(&cell), "{turns:?}");
}

#[test]
fn a_failing_owed_write_keeps_yielding_while_its_shard_record_s_attempts_rise() {
    let (mut cell, before) = two_shards_at_one_write();
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[0], layout, true);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = attached(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let failing = Key::Replacement(shard(1));
    cell.faults.borrow_mut().unwritten.push(failing);
    let witnessed = |cell: &Cell| {
        let owing = cell.zone.owed.get(&shard(1));
        owing.is_some_and(|owing| owing.retired.is_some())
    };
    let owed = (0..40).any(|_| {
        cell.tick();
        witnessed(&cell) && replace_marked(&cell, 1)
    });
    assert!(owed, "the abandon keeps its witness and its mark");
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let flipped = before[1].generation.get() + 1;
    let mut turns = Vec::new();
    for _ in 0..16 + FENCE_TICKS {
        if cell.shard(2).generation.get() == flipped {
            break;
        }
        plant_shard(&cell, 1, |record| record.attempts += 1);
        turns.push(turn(&mut cell, replacement));
    }
    assert_eq!(starved_and_unmarked(&turns), NO_TICKS, "{turns:?}");
    assert!(turns.len() >= 4, "{turns:?}");
    assert_eq!(cell.shard(2).generation.get(), flipped, "{turns:?}");
    assert!(witnessed(&cell), "{turns:?}");
}

fn plant_receipt(cell: &Cell, number: u32, change: impl FnOnce(&mut Receipt)) {
    let key = Key::Replacement(shard(number));
    let mut store = cell.store().clone();
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut planted = receipt(cell, number).unwrap();
    change(&mut planted);
    let write = Write::Exact {
        expect: item.version,
        value: planted.encoded(&key).unwrap(),
    };
    let written = store.write(&key, &write);
    assert!(matches!(written, Written::Committed(_)), "{written:?}");
}

#[test]
fn a_failing_latch_keeps_yielding_while_its_receipt_s_attempt_alternates() {
    let (mut cell, before) = two_shards_at_one_write();
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[0], layout, false);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = attached(&mut cell);
    let failing = Key::Replacement(shard(1));
    cell.faults.borrow_mut().unwritten.push(failing);
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let marked = (0..40).any(|_| {
        cell.tick();
        replace_marked(&cell, 1)
    });
    assert!(marked, "the latch spends a write");
    let flipped = before[1].generation.get() + 1;
    let mut turns = Vec::new();
    for tick in 0..16 + FENCE_TICKS {
        if cell.shard(2).generation.get() == flipped {
            break;
        }
        let attempt = 1 + u32::from(tick % 2 == 0);
        plant_receipt(&cell, 1, |receipt| receipt.attempt = attempt);
        turns.push(turn(&mut cell, replacement));
    }
    assert_eq!(starved_and_unmarked(&turns), NO_TICKS, "{turns:?}");
    assert!(turns.len() >= 4, "{turns:?}");
    assert_eq!(cell.shard(2).generation.get(), flipped, "{turns:?}");
    let unknown = Some(Verdict::Wait(Reason::Unknown));
    let failed = turns.iter().filter(|(steps, ..)| steps[0] == unknown);
    assert_eq!(failed.count(), turns.len(), "{turns:?}");
    let kept = receipt(&cell, 1).map(|held| (held.phase, held.held));
    assert_eq!(kept, Some((Phase::Created(replacement), false)));
}

/// A survey ends an entry with no witness over a record short of retired, whatever the shard's step does. The
/// retired-state write of shard 1's abandon returns unknown and commits nothing, and another reconciler then
/// latches the hold. The next actuation reads the receipt held and ends the entry, and the receipt stays held.
/// Another reconciler's rejection then retires the replacement. After the operator's release the loop reads
/// the receipt as a rejection.
#[test]
fn a_hold_over_a_retirement_that_committed_nothing_ends_its_entry_and_keeps_the_receipt() {
    let (mut cell, _) = lost_zone();
    cell.fixture.waiting = true;
    let replacement = recorded(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let unknown = answers(&cell, Arm::Timeout { commit: false });
    assert_eq!(retiring(&mut cell, replacement, unknown), UNKNOWN);
    let witnessed = |cell: &Cell| {
        let owing = cell.zone.owed.get(&shard(1));
        owing.map(|owing| owing.retired.is_some())
    };
    assert_eq!(witnessed(&cell), Some(false));
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    let held = receipt(&cell, 1);
    let from = cell.fixture.world.events().len();
    let survey = cell.survey();
    assert_eq!(witnessed(&cell), Some(false), "the held survey alone");
    cell.actuate(&survey);
    cell.after_actuate();
    assert_eq!(witnessed(&cell), None, "the held survey ends the entry");
    assert_eq!(
        writes(&cell, from),
        [Key::Shard(shard(1))],
        "the loop writes the barrier of a hold it read held"
    );
    assert_eq!(receipt(&cell, 1), held);
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    let rejected = rejection(&cell, replacement);
    peer(&cell).retire_spare(shard(1), &rejected).unwrap();
    cell.fixture.world.volume(replacement, in_use());
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    waits_for_the_operator(&mut cell, replacement, 6);
}

/// `Stage` identifies the retirement write that receives the fault.
#[derive(Debug, Clone, Copy)]
enum Stage {
    ReceiptFence,
    SpareRemoval,
    RetiredState,
    Settling,
}

/// `Planned` identifies the records a row's retirement starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Planned {
    NamedSpare,
    Recorded,
    RetiredByPeer,
}

/// After a retirement call fails, `ZoneLoop` keeps the abandon's `owed` entry exactly when the volume's retired
/// state has committed or may still commit.
#[test]
fn a_failed_retirement_keeps_its_entry_by_the_write_that_failed() {
    let unknown = Arm::Timeout { commit: false };
    let rows = [
        (
            Planned::NamedSpare,
            Stage::ReceiptFence,
            unknown,
            [0, 0, 0],
            false,
        ),
        (
            Planned::NamedSpare,
            Stage::SpareRemoval,
            unknown,
            [1, 0, 0],
            false,
        ),
        (
            Planned::NamedSpare,
            Stage::RetiredState,
            unknown,
            [1, 1, 0],
            true,
        ),
        (
            Planned::NamedSpare,
            Stage::RetiredState,
            Arm::Unsent,
            [1, 1, 0],
            false,
        ),
        (
            Planned::Recorded,
            Stage::RetiredState,
            unknown,
            [0, 0, 0],
            true,
        ),
        (
            Planned::Recorded,
            Stage::RetiredState,
            Arm::Unsent,
            [0, 0, 0],
            false,
        ),
        (
            Planned::Recorded,
            Stage::RetiredState,
            Arm::DoubleWin,
            [0, 0, 2],
            true,
        ),
        (
            Planned::Recorded,
            Stage::Settling,
            Arm::Unsent,
            [0, 0, 1],
            true,
        ),
        (
            Planned::RetiredByPeer,
            Stage::Settling,
            Arm::Unsent,
            [0, 0, 0],
            true,
        ),
    ];
    for row in rows {
        let (planned, stage, arm, committed, kept) = row;
        let (mut cell, lost) = lost_zone();
        let replacement = match planned {
            Planned::NamedSpare => named(&mut cell),
            Planned::Recorded | Planned::RetiredByPeer => recorded(&mut cell),
        };
        if planned == Planned::RetiredByPeer {
            let rejected = rejection(&cell, replacement);
            peer(&cell).retire_spare(shard(1), &rejected).unwrap();
        }
        cell.fixture.world.volume(replacement, error());
        let world = &mut cell.fixture.world;
        let rows = world.volumes.iter().filter(|row| row.volume == lost.active);
        let ids = rows.flat_map(|row| row.attachments.iter().filter_map(|id| InstanceId::new(id)));
        for listed in ids.collect::<Vec<_>>() {
            world.detach(lost.active, listed);
        }
        let keys = [
            Key::Replacement(shard(1)),
            Key::Shard(shard(1)),
            Key::Volume(replacement),
        ];
        let faulted = match stage {
            Stage::ReceiptFence => keys[0],
            Stage::SpareRemoval | Stage::Settling => keys[1],
            Stage::RetiredState => keys[2],
        };
        let before = keys.map(|key| versions(&cell, key));
        let fault = answers(&cell, arm);
        let fault: Box<dyn FnOnce()> = match arm {
            Arm::DoubleWin => {
                let store = cell.store().clone();
                Box::new(move || {
                    plant_stored(&store, replacement, |_| {});
                    fault();
                })
            }
            _ => fault,
        };
        let step = writing(&mut cell, faulted, fault);
        let verdict = match arm {
            Arm::Unsent => Verdict::Wait(Reason::Store),
            Arm::DoubleWin => Verdict::Alarm(Reason::Withdrawn),
            _ => Verdict::Wait(Reason::Unknown),
        };
        assert_eq!(step, Some((verdict, None)), "{row:?}");
        let after = keys.map(|key| versions(&cell, key));
        let grew: Vec<usize> = (after.iter().zip(before))
            .map(|(after, before)| after - before)
            .collect();
        assert_eq!(grew, committed, "{row:?}");
        let entry = (cell.zone.owed.get(&shard(1))).map(|owing| owing.retired.is_some());
        assert_eq!(entry, kept.then_some(false), "{row:?}");
    }
}

/// How the store refuses the retired-state write of shard 1's abandon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// The write ends before its first request byte, and the rejection follows the call.
    Unsent,
    /// The rejection retires the record between the abandon's read of it and its write.
    Condition,
}

/// An abandon whose retired-state write the store refused keeps no entry: the call retired nothing. Another
/// reconciler's rejection retires the replacement and leaves the receipt. The loop reads the receipt as that
/// rejection, and the receipt keeps its attempt and its version.
#[test]
fn a_refused_retired_state_write_leaves_another_reconciler_s_rejection_to_the_operator() {
    for refused in [Refused::Unsent, Refused::Condition] {
        let (mut cell, _) = lost_zone();
        cell.fixture.waiting = true;
        let replacement = recorded(&mut cell);
        cell.fixture.world.volume(replacement, error());
        let rejected = rejection(&cell, replacement);
        let stored = versions(&cell, Key::Replacement(shard(1)));
        let then = match refused {
            Refused::Unsent => answers(&cell, Arm::Unsent),
            Refused::Condition => {
                let store = cell.store().clone();
                let rejected = rejected.clone();
                Box::new(move || {
                    let mut other = Reconciler::new(reconciler_client(&store));
                    other.retire_spare(shard(1), &rejected).unwrap();
                })
            }
        };
        let written = versions(&cell, Key::Volume(replacement));
        let step = retiring(&mut cell, replacement, then);
        let wait = match refused {
            Refused::Unsent => Reason::Store,
            Refused::Condition => Reason::Moved,
        };
        assert_eq!(step, Some((Verdict::Wait(wait), None)), "{refused:?}");
        assert!(cell.zone.owed.is_empty(), "{refused:?}");
        if refused == Refused::Unsent {
            assert_eq!(versions(&cell, Key::Volume(replacement)), written);
            peer(&cell).retire_spare(shard(1), &rejected).unwrap();
        }
        let retired = versions(&cell, Key::Volume(replacement));
        assert_eq!(retired, written + 1, "{refused:?}");
        cell.fixture.world.volume(replacement, in_use());
        waits_for_the_operator(&mut cell, replacement, 6);
        let held = versions(&cell, Key::Replacement(shard(1)));
        assert_eq!(held, stored, "{refused:?}");
    }
}

/// The store parks shard 1's retirement write and returns `UNKNOWN`, and another reconciler latches the hold.
/// The loop discards one survey unactuated, which keeps the `owed` entry. The parked write commits between the
/// next survey and its actuation. That actuation clears shard 1's `owed` entry while the receipt is held.
#[test]
fn a_retired_state_write_that_commits_behind_the_next_survey_leaves_the_receipt_to_the_operator() {
    let (mut cell, _) = lost_zone();
    cell.fixture.waiting = true;
    let replacement = recorded(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let parks = answers(&cell, Arm::Hold);
    assert_eq!(retiring(&mut cell, replacement, parks), UNKNOWN);
    let parked: Vec<Key> = (cell.store().0.borrow().parked().iter())
        .map(|(key, _)| *key)
        .collect();
    assert_eq!(parked, [Key::Volume(replacement)]);
    let witnessed = |cell: &Cell| {
        let owing = cell.zone.owed.get(&shard(1));
        owing.map(|owing| owing.retired.is_some())
    };
    assert_eq!(witnessed(&cell), Some(false));
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    cell.fixture.world.volume(replacement, in_use());
    let discarded = cell.survey();
    let survey = cell.survey();
    let gate = StandbyGate::qualified();
    let refused = (cell.zone).actuate(&gate, &discarded, cell.now_us, &mut cell.fixture.world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(witnessed(&cell), Some(false), "the discarded survey");
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    drop(cell.store().release());
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    let from = cell.fixture.world.events().len();
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    assert_eq!(replace_of(&outcomes, 1), None);
    assert_eq!(witnessed(&cell), None);
    assert_eq!(
        writes(&cell, from),
        [Key::Shard(shard(1))],
        "the loop writes the barrier of a hold it read held"
    );
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    waits_for_the_operator(&mut cell, replacement, 6);
}

/// The store parks shard 1's retirement write and returns `UNKNOWN`. The write commits after one survey reads
/// the record. The next survey supersedes the pre-commit survey. The `owed` entry survives, and the
/// next step settles the shard record and opens attempt 2.
#[test]
fn a_retired_state_write_that_commits_behind_a_discarded_survey_is_resumed_by_the_next_survey() {
    let (mut cell, _) = lost_zone();
    let replacement = recorded(&mut cell);
    cell.fixture.world.volume(replacement, error());
    let parks = answers(&cell, Arm::Hold);
    assert_eq!(retiring(&mut cell, replacement, parks), UNKNOWN);
    cell.fixture.world.volume(replacement, in_use());
    let discarded = cell.survey();
    let read = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().ok()?;
        let held = view.shards.iter().find(|held| held.shard == shard(1))?;
        let records = held.records.as_ref().ok()?.as_ref()?;
        records.replacement.as_ref().map(|record| record.state)
    };
    assert!(read(&discarded).is_some_and(|state| state < VolumeState::Retired));
    drop(cell.store().release());
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    let from = cell.fixture.world.events().len();
    assert_eq!(step_of(&mut cell, 1), ABANDONED);
    let sent = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
    assert_eq!(writes(&cell, from), sent);
    let gate = StandbyGate::qualified();
    let refused = (cell.zone).actuate(&gate, &discarded, cell.now_us, &mut cell.fixture.world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((2, Phase::Open)));
    assert!(cell.zone.owed.is_empty());
}

/// Shard 1 names the replacement as its spare; the retired record has `shard = None`. The settling shard
/// write of the abandon commits with its reply lost, and the call keeps its `owed` entry.
/// The next actuation reports a `ForeignVolume` alarm and clears the `owed` entry.
#[test]
fn a_settled_spare_whose_record_names_no_shard_ends_its_entry_at_the_next_actuation() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let replacement = named(&mut cell);
    for id in cell.listed(1) {
        let attached = InstanceId::new(&id).expect("a listed instance");
        cell.fixture.world.detach(lost.active, attached);
    }
    plant_record(&cell, replacement, |held| {
        held.state = VolumeState::Retired;
        held.shard = None;
    });
    cell.fixture.world.volume(replacement, error());
    let lost_reply = answers(&cell, Arm::Timeout { commit: true });
    let settling = writing(&mut cell, Key::Shard(shard(1)), lost_reply);
    assert_eq!(settling, UNKNOWN);
    assert_eq!(cell.shard(1).spare, None, "the settling write committed");
    let witnessed = (cell.zone.owed.get(&shard(1))).map(|owing| owing.retired.is_some());
    assert_eq!(witnessed, Some(false));
    let stored = versions(&cell, Key::Replacement(shard(1)));
    let foreign = Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume));
    for tick in 0..4 {
        let from = cell.fixture.world.events().len();
        let step = step_of(&mut cell, 1);
        assert!(cell.zone.owed.is_empty(), "tick {tick}: {step:?}");
        assert_eq!(step, Some((foreign, None)), "tick {tick}");
        assert_eq!(writes(&cell, from), [], "tick {tick}");
    }
    cell.fixture.world.volume(replacement, in_use());
    waits_for_the_operator(&mut cell, replacement, 6);
    assert_eq!(versions(&cell, Key::Replacement(shard(1))), stored);
}

/// An entry kept behind a retired-state write that returned unknown resumes on a retired record from either
/// writer: the write itself, committed with its reply lost, or another reconciler's rejection behind a write
/// that committed nothing. The volume lists `in_use`, and the next step settles the shard record, takes the
/// witness and opens attempt 2.
#[test]
fn an_unknown_retired_state_write_is_resumed_by_a_retired_record_of_either_writer() {
    for own in [true, false] {
        let (mut cell, _) = lost_zone();
        let replacement = recorded(&mut cell);
        cell.fixture.world.volume(replacement, error());
        let written = versions(&cell, Key::Volume(replacement));
        let unknown = answers(&cell, Arm::Timeout { commit: own });
        assert_eq!(
            retiring(&mut cell, replacement, unknown),
            UNKNOWN,
            "own {own}"
        );
        let witnessed = (cell.zone.owed.get(&shard(1))).map(|owing| owing.retired.is_some());
        assert_eq!(witnessed, Some(false), "own {own}");
        let committed = versions(&cell, Key::Volume(replacement)) - written;
        assert_eq!(committed, usize::from(own), "own {own}");
        if !own {
            let rejected = rejection(&cell, replacement);
            peer(&cell).retire_spare(shard(1), &rejected).unwrap();
        }
        assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
        cell.fixture.world.volume(replacement, in_use());
        let from = cell.fixture.world.events().len();
        assert_eq!(step_of(&mut cell, 1), ABANDONED, "own {own}");
        let sent = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
        assert_eq!(writes(&cell, from), sent, "own {own}");
        let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
        assert_eq!(next, Some((2, Phase::Open)), "own {own}");
        assert!(cell.zone.owed.is_empty(), "own {own}");
    }
}

/// Each variant names how a survey comes to hold no records of shard 1.
#[derive(Debug, Clone, Copy)]
enum Stalled {
    /// A failed read of the replacement record leaves the shard in the view with `records` set to `Err`.
    Unread,
    /// A failed directory read leaves the observation with `zone` set to `Err`.
    Unviewed,
}

/// A witnessless `owed` entry stands until a survey reads its shard's records (ABANDON-OWED).
#[test]
fn an_unknown_retired_state_write_stands_until_a_survey_reads_its_shard_s_records() {
    for stalled in [Stalled::Unread, Stalled::Unviewed] {
        let (mut cell, _) = lost_zone();
        let replacement = recorded(&mut cell);
        cell.fixture.world.volume(replacement, error());
        let unknown = answers(&cell, Arm::Timeout { commit: false });
        let failed = retiring(&mut cell, replacement, unknown);
        assert_eq!(failed, UNKNOWN, "{stalled:?}");
        assert!(record_of(&cell, replacement).state < VolumeState::Retired);
        for tick in 0..3 {
            let from = cell.fixture.world.events().len();
            let survey = match stalled {
                Stalled::Unread => {
                    cell.faults.borrow_mut().unread = Some(Key::Volume(replacement));
                    let survey = cell.survey();
                    cell.faults.borrow_mut().unread = None;
                    survey
                }
                Stalled::Unviewed => {
                    (cell.zone).survey(Err(Unreachable), &mut cell.fixture.world, cell.now_us)
                }
            };
            let unread = match (&survey.observation().zone, stalled) {
                (Ok(view), Stalled::Unread) => {
                    (view.shards.iter()).any(|held| held.shard == shard(1) && held.records.is_err())
                }
                (Err(_), Stalled::Unviewed) => true,
                _ => false,
            };
            assert!(
                unread,
                "{stalled:?}, tick {tick}: the survey holds records of shard 1"
            );
            assert_eq!(survey.status().owed, 1, "{stalled:?}, tick {tick}");
            cell.actuate(&survey);
            cell.after_actuate();
            let witnessed = (cell.zone.owed.get(&shard(1))).map(|owing| owing.retired.is_some());
            assert_eq!(witnessed, Some(false), "{stalled:?}, tick {tick}");
            assert_eq!(writes(&cell, from), [], "{stalled:?}, tick {tick}");
            if tick == 1 {
                let rejected = rejection(&cell, replacement);
                peer(&cell).retire_spare(shard(1), &rejected).unwrap();
                assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
            }
        }
        cell.fixture.world.volume(replacement, in_use());
        let from = cell.fixture.world.events().len();
        assert_eq!(step_of(&mut cell, 1), ABANDONED, "{stalled:?}");
        let sent = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
        assert_eq!(writes(&cell, from), sent, "{stalled:?}");
        let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
        assert_eq!(next, Some((2, Phase::Open)), "{stalled:?}");
        assert!(cell.zone.owed.is_empty(), "{stalled:?}");
    }
}

/// A survey that ends a stale entry frees its slot of the bound. Shard 2's replacement is recorded and its active
/// volume lists `in_use` again. Shard 1's first replacement is abandoned, and the retirement of its second
/// commits nothing: the entry it leaves is the loop's `OWED_MAX`th, beside `OWED_MAX - 1` witnesses under listed
/// shards that hold no record, and a hold then latches over shard 1's receipt. Shard 2's replacement then lists
/// `error`. Its abandon raises no `Owed`: it retires the volume and opens attempt 2, every witness stays, and
/// shard 1's receipt stays held over a record short of retired.
#[test]
fn a_survey_that_ends_a_stale_entry_admits_another_shard_s_abandon_at_the_bound() {
    let mut config = config_of(8);
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before[1], layout, true);
    cell.fixture.world.volume(before[1].active, error());
    let recorded_second = Some((Verdict::Advance, Some(Replaced::Recorded)));
    let other = (0..40).any(|_| step_of(&mut cell, 2) == recorded_second);
    assert!(other, "shard 2's replacement is recorded");
    let other = receipt(&cell, 2)
        .and_then(|held| held.phase.volume())
        .unwrap();
    cell.fixture.world.volume(before[1].active, in_use());
    cell.tick();
    cell.fixture.world.volume(before[0].active, error());
    let first = recorded(&mut cell);
    cell.fixture.world.volume(first, error());
    let abandons = (0..40).any(|_| step_of(&mut cell, 1) == ABANDONED);
    assert!(abandons, "shard 1's first replacement is abandoned");
    let second = recorded(&mut cell);
    let beside = witnessed_beside(&mut cell, first, 1..OWED_MAX);
    let held = receipt(&cell, 1).unwrap();
    cell.fixture.world.volume(second, error());
    let unknown = answers(&cell, Arm::Timeout { commit: false });
    assert_eq!(retiring(&mut cell, second, unknown), UNKNOWN);
    assert_eq!(cell.zone.owed.len(), OWED_MAX);
    let latched = peer(&cell).latch(&StandbyGate::qualified(), held.request);
    assert!(latched.unwrap().value().held);
    let stale = receipt(&cell, 1);
    cell.fixture.world.volume(other, error());
    let survey = cell.survey();
    assert_eq!(cell.zone.owed.len(), OWED_MAX, "the survey alone");
    assert_eq!(survey.status().owed, OWED_MAX);
    cell.actuate(&survey);
    cell.after_actuate();
    assert_eq!(cell.zone.owed.len(), OWED_MAX - 1, "the actuation");
    let mut steps = Vec::new();
    for _ in 0..40 {
        let step = step_of(&mut cell, 2);
        steps.push(step);
        if step == ABANDONED {
            break;
        }
    }
    let refused = Some((Verdict::Alarm(Reason::Owed), None));
    assert!(!steps.contains(&refused), "{steps:?}");
    assert_eq!(steps.last(), Some(&ABANDONED), "{steps:?}");
    assert_eq!(record_of(&cell, other).state, VolumeState::Retired);
    let next = receipt(&cell, 2).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((2, Phase::Open)));
    assert_eq!(cell.zone.owed.len(), OWED_MAX - 1);
    assert_eq!(
        witnessed(&cell, &beside),
        OWED_MAX - 1,
        "every witness stays"
    );
    assert_eq!(receipt(&cell, 1), stale);
    assert!(record_of(&cell, second).state < VolumeState::Retired);
}

/// The shard record moves to the generation of the receipt's request, so `pending` returns `None` for the
/// stored receipt. The survey retains shard 1's owed entry; its actuation clears the entry and preserves the
/// stored versions of the receipt and of the retired record.
#[test]
fn a_receipt_that_is_pending_no_longer_ends_the_owed_write() {
    let (mut cell, replacement) = retired_under_its_receipt();
    let held = receipt(&cell, 1).unwrap();
    plant_shard(&cell, 1, |record| {
        record.generation = held.request.generation
    });
    cell.fixture.world.volume(cell.shard(1).active, in_use());
    cell.faults.borrow_mut().unwritten.clear();
    let stored = [
        Key::Shard(shard(1)),
        Key::Replacement(shard(1)),
        Key::Volume(replacement),
    ];
    let before = stored.map(|key| versions(&cell, key));
    let survey = cell.survey();
    let view = survey.observation().zone.as_ref().unwrap();
    let read = view.shards.iter().find(|read| read.shard == shard(1));
    let records = read.and_then(|read| read.records.as_ref().ok()?.as_ref());
    let records = records.expect("the survey reads shard 1's records");
    assert_eq!(records.receipt.as_ref(), Some(&held));
    assert_eq!(pending(records), None);
    assert!(cell.zone.owed.contains_key(&shard(1)), "the survey alone");
    let from = cell.fixture.world.events().len();
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    assert!(cell.zone.owed.is_empty(), "the actuation");
    let effect = replace_of(&outcomes, 1).and_then(|step| step.replaced);
    assert_ne!(effect, Some(Replaced::Abandoned));
    let sent = writes(&cell, from);
    assert!(stored.iter().all(|key| !sent.contains(key)), "{sent:?}");
    assert_eq!(stored.map(|key| versions(&cell, key)), before);
    assert_eq!(receipt(&cell, 1), Some(held));
}

/// `ZoneStatus::owed` is the entry count at each survey. The survey before the `ABANDONED` outcome reports one
/// owed entry; the next survey reports zero.
#[test]
fn the_status_counts_the_owed_abandons_at_each_survey() {
    let (mut cell, _) = retired_under_its_receipt();
    let (survey, _) = cell.tick();
    assert_eq!(survey.status().owed, 1);
    cell.faults.borrow_mut().unwritten.clear();
    let (survey, outcomes) = cell.tick();
    assert_eq!(survey.status().owed, 1, "the survey ahead of the write");
    let step = replace_of(&outcomes, 1).map(|step| (step.verdict, step.replaced));
    assert_eq!(step, ABANDONED);
    let (survey, _) = cell.tick();
    assert_eq!(survey.status().owed, 0);
}

#[test]
fn a_store_answer_of_unknown_log_or_regression_alone_may_commit() {
    let regressed = Regression::Value(Key::Replacement(shard(1)));
    let open = [
        StoreError::Unknown,
        StoreError::Log,
        StoreError::Regression(regressed),
        StoreError::Regression(Regression::Checkpoint(shard(1))),
    ];
    for answer in open {
        assert!(ReconcileError::Store(answer).may_commit(), "{answer:?}");
    }
    let closed = [
        ReconcileError::Store(StoreError::Unavailable),
        ReconcileError::Store(StoreError::Refused(Refusal::Condition)),
        ReconcileError::Store(StoreError::Refused(Refusal::Unsent)),
        ReconcileError::Store(StoreError::Refused(Refusal::Rejected)),
        ReconcileError::Store(StoreError::Refused(Refusal::Denied)),
        ReconcileError::Store(StoreError::Absent),
        ReconcileError::Store(StoreError::AttemptsExhausted),
        ReconcileError::Store(StoreError::Withdrawn),
        ReconcileError::Store(StoreError::Namespace),
        ReconcileError::Store(StoreError::Codec(CodecError::Length)),
        ReconcileError::Store(StoreError::Successor(SuccessorRule::Identity)),
        ReconcileError::Store(StoreError::Flip(FlipRefusal::NoSpare)),
        ReconcileError::Store(StoreError::Stale(Stale::Target)),
        ReconcileError::Layout(LayoutRefusal::TooFewSlots { slots: 0 }),
        ReconcileError::Population(crate::failover::standbys::Refusal::Full),
        ReconcileError::Settle(SettleError::Unread),
        ReconcileError::Conflict,
        ReconcileError::Stale,
        ReconcileError::Retry,
        ReconcileError::Named,
        ReconcileError::Held,
        ReconcileError::ForeignVolume,
        ReconcileError::Unclean,
        ReconcileError::Exhausted,
        ReconcileError::SingleReach,
        ReconcileError::Unlisted,
        ReconcileError::Create(CreateError::Unknown),
        ReconcileError::Create(CreateError::Failed),
    ];
    for error in closed {
        assert!(!error.may_commit(), "{error:?}");
    }
}
