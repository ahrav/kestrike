//! ABANDON-OWED in `zone_loop::replace`: while the loop keeps the entry of its own abandon, its step sends the
//! receipt's move for the retired volume. A loop with no entry reads the same records as a rejection.

use crate::failover::loss::{Health, Phase, Receipt, Request};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{VolumeId, VolumeState};
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::zone_loop::actuate::{Reason, Verdict};
use crate::failover::zone_loop::replace::{OWED_MAX, Owing, Replaced};
use crate::net::ownership::ShardGeneration;
use crate::storage::store::Key;

use super::actuate::{Cell, reconciler_client, relist, shard};
use super::config::config_of;
use super::observe::{error, in_use};
use super::replace::{
    attach_requests, attached, fail_next_write_to, lost_zone, open_with, peer, receipt, record_of,
    recorded,
};
use super::spend::foreign_instance;
use super::turns::replace_of;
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

/// A restarted loop starts with an empty `owed` and reads the receipt over the retired record as a rejection:
/// its step raises `Foreign`, the write log stays empty, and the receipt keeps attempt 1 for the operator. Once
/// the replacement lists `error` again, ABANDON-ENTRY settles the shard record, takes the witness and opens
/// attempt 2.
#[test]
fn a_restarted_loop_reads_the_receipt_over_a_retired_volume_as_a_rejection() {
    let (mut cell, replacement) = retired_under_its_receipt();
    cell.fixture.world.volume(replacement, in_use());
    cell.faults.borrow_mut().unwritten.clear();
    cell.restart();
    assert!(cell.zone.owed.is_empty());
    let before = standing(&cell, replacement);
    let foreign = Some((Verdict::Alarm(Reason::Foreign), None));
    let mut alarms = 0;
    for tick in 0..40 {
        let from = cell.fixture.world.events().len();
        let step = step_of(&mut cell, 1);
        alarms += usize::from(step == foreign);
        assert_eq!(writes(&cell, from), [], "tick {tick}: {step:?}");
    }
    assert!(alarms >= 20, "{alarms} alarms");
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
    assert_eq!(standing(&cell, replacement), before);
    assert!(cell.zone.owed.is_empty());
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
    let first = recorded(&mut cell);
    cell.fixture.world.volume(first, error());
    let abandons = (0..40).any(|_| step_of(&mut cell, 1) == ABANDONED);
    assert!(abandons, "the first replacement is abandoned");
    let second = recorded(&mut cell);
    assert_ne!(second, first);
    let target = Target::of(&cell.shard(1));
    let request = Retirement::new(first, Role::Spare, target, Trigger::VolumeState).unwrap();
    let unstarted = |number: usize| shard(100 + u32::try_from(number).unwrap());
    relist(&mut cell, |shards| {
        let listed = shards[0];
        shards.extend((0..OWED_MAX).map(|number| {
            let shard = unstarted(number);
            crate::failover::zone_loop::directory::ShardEntry { shard, ..listed }
        }));
    });
    let held = receipt(&cell, 1).unwrap();
    for number in 0..OWED_MAX {
        let retired = peer(&cell).retire_spare(shard(1), &request).unwrap();
        let owing = Owing {
            request: held.request,
            attempt: 1,
            volume: first,
            retired: Some(retired),
        };
        assert!(cell.zone.owed.insert(unstarted(number), owing).is_none());
    }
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
    assert!(cell.zone.owed.remove(&unstarted(0)).is_some());
    assert_eq!(step_of(&mut cell, 1), ABANDONED);
    assert_eq!(record_of(&cell, second).state, VolumeState::Retired);
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((3, Phase::Open)));
    assert_eq!(cell.zone.owed.len(), OWED_MAX - 1);
}

/// Another reconciler moves the receipt to attempt 2 while the loop keeps the witness. The loop's next
/// actuation reads the receipt at `Phase::Open`, drops the witness and leaves the receipt at attempt 2.
#[test]
fn a_receipt_another_reconciler_moved_ends_the_owed_write() {
    let (mut cell, replacement) = retired_under_its_receipt();
    assert!(cell.zone.owed.contains_key(&shard(1)));
    let observed = receipt(&cell, 1).unwrap();
    let target = Target::of(&cell.shard(1));
    let request = Retirement::new(replacement, Role::Spare, target, Trigger::VolumeState).unwrap();
    let mut other = peer(&cell);
    let retired = other.retire_spare(shard(1), &request).unwrap();
    let gate = StandbyGate::qualified();
    let moved = other.abandon(&gate, shard(1), &observed, &retired, 0);
    assert_eq!(moved.unwrap().value().attempt, 2);
    cell.faults.borrow_mut().unwritten.clear();
    cell.tick();
    assert!(cell.zone.owed.is_empty());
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
        let mut config = config_of(8);
        config.writes_per_tick = 1;
        config.replacements_inflight_max = 2;
        let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
        cell.run_until(400, Cell::designated);
        let before = [cell.shard(1), cell.shard(2)];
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
        for tick in 0..12 {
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
        let flipped = before[1].generation.get() + 1;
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
    cell.fixture.world.volume(replacement, in_use());
    cell.faults.borrow_mut().unwritten.clear();
    let listed = cell.fixture.listing.clone().unwrap().shards;
    relist(&mut cell, |shards| {
        shards.retain(|entry| entry.shard != shard(1))
    });
    cell.tick();
    assert!(cell.zone.owed.is_empty());
    relist(&mut cell, |shards| *shards = listed);
    let foreign = Some((Verdict::Alarm(Reason::Foreign), None));
    let mut alarms = 0;
    for tick in 0..40 {
        let from = cell.fixture.world.events().len();
        let step = step_of(&mut cell, 1);
        alarms += usize::from(step == foreign);
        assert_eq!(writes(&cell, from), [], "tick {tick}: {step:?}");
    }
    assert!(alarms >= 20, "{alarms} alarms");
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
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
    let mut sent = false;
    for _ in 0..40 {
        fail_next_write_to(&cell, Key::Volume(replacement), None);
        let step = step_of(&mut cell, 1);
        sent = cell.zone.owed.contains_key(&shard(1));
        if sent {
            assert_eq!(step, UNKNOWN, "the retired-state write returns unknown");
            break;
        }
    }
    assert!(sent, "the abandon spends its write");
    *cell.hook.borrow_mut() = None;
    cell.faults.borrow_mut().at = None;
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

/// ONE-ATTEMPT at `writes_per_tick = 1`: shard 1's owed step runs ahead of shard 2's attach record, which is due
/// a write. With the receipt as the survey read it, the owed write takes the tick's write, returns unknown and
/// leaves its mark, and shard 2's step waits `Budget`. Where another reconciler moved the receipt after the
/// survey, or the step's receipt read fails, the owed step returns ahead of its spend: it takes no write and
/// leaves no mark, shard 2's step advances on the same tick, and the entry keeps its witness. The next survey
/// reads the moved receipt and ends the entry.
#[test]
fn an_owed_step_that_its_receipt_read_stops_leaves_the_tick_s_write_to_the_next_shard() {
    let mut rows = Vec::new();
    for since in [Since::Unchanged, Since::Moved, Since::Unread] {
        let mut config = config_of(8);
        config.writes_per_tick = 1;
        config.replacements_inflight_max = 2;
        let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
        cell.run_until(400, Cell::designated);
        let before = [cell.shard(1), cell.shard(2)];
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
                let target = Target::of(&cell.shard(1));
                let trigger = Trigger::VolumeState;
                let request = Retirement::new(replacement, Role::Spare, target, trigger).unwrap();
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
            cell.tick();
            assert!(cell.zone.owed.is_empty());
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
            UNKNOWN,
            stopped(Reason::Budget),
            (0, 1),
            kept,
        ),
        (Since::Moved, stopped(Reason::Moved), recorded, (1, 0), kept),
        (
            Since::Unread,
            stopped(Reason::Store),
            recorded,
            (1, 0),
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
