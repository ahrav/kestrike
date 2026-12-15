//! ABANDON-OWED in `zone_loop::replace`: a pending receipt that holds `Phase::Created(volume)` over a volume
//! record at `VolumeState::Retired` is an abandon owed. The loop's only write for that volume moves the receipt
//! to its next attempt.

use crate::failover::loss::{Health, Phase};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{VolumeId, VolumeState};
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::zone_loop::actuate::{Reason, Verdict};
use crate::failover::zone_loop::replace::{OWED_MAX, Owing, Replaced};
use crate::storage::store::Key;

use super::actuate::{Cell, shard};
use super::config::config_of;
use super::observe::{error, in_use};
use super::replace::{
    attach_requests, attached, lost_zone, open_with, peer, receipt, record_of, recorded,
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

/// `OWED_MAX` witnesses stand under shards outside the directory. Shard 1's abandon of its second replacement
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
    for outside in 0..OWED_MAX {
        let retired = peer(&cell).retire_spare(shard(1), &request).unwrap();
        let owing = Owing {
            volume: first,
            retired,
        };
        let key = shard(100 + u32::try_from(outside).unwrap());
        assert!(cell.zone.owed.insert(key, owing).is_none());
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
    assert!(cell.zone.owed.remove(&shard(100)).is_some());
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
