//! Retiring more slots than the pool holds requires slot reuse.

use super::*;
use crate::storage::{SlotIndex, SlotPartition, SlotState, SuffixShort};

const POOL_SLOTS: u32 = 64;

const RETIREMENTS: u32 = 3 * POOL_SLOTS;

const TURNS: u64 = 15_000;

struct Churned {
    exit: Exit,
    /// The fixture counts published FILLs and `FillPublishError::History` refusals as retirements.
    retirements: u32,
    most_retired: usize,
    /// The turns on which a FILL found no room while a removed slot waited for its return.
    waits: u32,
    /// The FILLs that took their room behind such a turn.
    went_on: u32,
    last: SlotPartition,
}

fn churned() -> Churned {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, None);
        let storage = stage.storage;
        let slots = || {
            let ledger = storage.pool_report().and_then(|report| report.ledger);
            ledger.expect("a live pool").slots
        };
        let store = stage.store.clone();
        let mut churn = Churn::new();
        let (mut most_retired, mut turns) = (0, 0u64);
        let (mut waits, mut went_on, mut waited) = (0, 0, None::<u64>);
        let mut removals = Vec::new();
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                let session = owner.tenure().get();
                let certified = (shard_record(&store).ancestry.as_slice().iter())
                    .rfind(|suffix| suffix.session == session)
                    .expect("the tenure recorded its suffix")
                    .certified;
                let above = removals.iter().filter(|block| **block >= certified).count();
                assert!(
                    slots().retired >= above,
                    "{above} removals lie at or above the store's certified end {certified} and {:?} holds fewer \
                     removed slots: one was handed out again behind the flush alone",
                    slots()
                );
                let before = (churn.published, churn.refused.len());
                churn.step(owner, storage, now);
                if churn.published > before.0 {
                    removals.push(storage.with_suffix(|log| log.last_block()).unwrap());
                }
                if churn.filling.is_some() {
                    if let Some(from) = waited.take() {
                        assert!(
                            certified > from,
                            "a FILL went on at the store's certified end {certified}, which does not cover the \
                             oldest removal it waited for, in block {from}"
                        );
                        went_on += 1;
                    }
                } else if (churn.published, churn.refused.len()) == before && storage.awaits_certified() {
                    waits += 1;
                    let waiting = slots().retired.min(removals.len());
                    waited = waited.or(removals[removals.len() - waiting..].first().copied());
                }
                most_retired = most_retired.max(slots().retired);
                turns += 1;
                let retirements = churn.published + churn.refused.len() as u32;
                ended.set(retirements >= RETIREMENTS || turns >= TURNS);
                exit
            },
        );
        assert!(
            (churn.refused.iter())
                .all(|refused| *refused == FillPublishError::History(SuffixShort::Room)),
            "{:?}",
            churn.refused
        );
        Churned {
            exit: served.exit,
            retirements: churn.published + churn.refused.len() as u32,
            most_retired,
            waits,
            went_on,
            last: slots(),
        }
    })
}

#[test]
fn a_tenure_under_fill_load_retires_three_slots_for_each_slot_of_its_pool() {
    let maintained = churned();
    assert_eq!(maintained.exit, Exit::Stopped);
    assert_eq!(
        maintained.retirements, RETIREMENTS,
        "{:?}, at most {} retired at once",
        maintained.last, maintained.most_retired
    );
    assert!(
        maintained.most_retired < POOL_SLOTS as usize / 2
            && maintained.last.free > POOL_SLOTS as usize / 2,
        "{:?}, at most {} retired at once",
        maintained.last,
        maintained.most_retired
    );
    assert!(
        maintained.waits > 0 && maintained.went_on > 0,
        "FILLs waited on {} turns for a removed slot's certified end, and {} went on behind it",
        maintained.waits,
        maintained.went_on
    );
}

/// Where the block of a removal stands that the tenure's own certified end has not passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Above {
    /// Under the cut of a Publish that kept the tenure's suffix with its certified end: a tenure that takes no
    /// journal block a second time, as behind a write of its metadata area that ended with no success.
    Cut,
    /// Under the cut of a Publish that reached the reserved end and dropped the tenure's suffix from the record. With
    /// `true` the last block below the cut is still out, so the journal's durable end lies one block below it.
    NoSuffix(bool),
    /// Under the cut of a Publish at the bound of a tenure that takes no journal block a second time.
    Bound,
    /// In the tenure's first block, behind a warm load.
    FirstBlock,
}

/// What a turn left: the cut of the stored record, the certified end of the tenure's own suffix in it, the end that
/// the volume took, and whether the removed object's slot came back.
type Left = (u64, Option<u64>, u64, bool);

/// What made a store step due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    /// The adopted Publish, on the turn of its adoption.
    Publish,
    /// The storage's ask for a certified end or another need of the log, ahead of the step period.
    Ask,
    /// The step period.
    Period,
}

#[derive(Debug)]
struct Waited {
    exit: Exit,
    /// The block of the removal.
    block: u64,
    /// Each change of what a turn left, from the turn behind the removal on.
    left: Vec<Left>,
    /// The steps sent from the removal on, or from the Publish on where one puts the block under a cut.
    steps: Vec<Due>,
    /// The record's cut and the log's durable end on the first turn that found no suffix of the tenure in the record.
    dropped: Option<(u64, u64)>,
    /// The turns on which an upload found no slot, and whether it took the one that came back.
    upload: (u32, bool),
    /// The last turn's reading of the log's head, its bound and the duties' word that a roll is due.
    log: (u64, u64, bool),
    /// How the log answers one record more on the last turn of a run that ends with the slot held.
    refusal: Option<SuffixRefusal>,
}

/// A tenure behind a warm load removes one object, and the case drives it to the state that `above` names. With
/// `waits` every other slot of the pool is taken, and an upload asks for one on each turn from that state on. The step
/// period lies past the run, but for a removal in the first block that no upload waits behind, so each other step goes
/// out for a reason of its own. At the bound the run ends 400 turns behind the Publish.
fn waited(above: Above, waits: bool) -> Waited {
    let first = above == Above::FirstBlock;
    staged_over(warm_volume_certified(0), |mut stage| {
        let period = if first && !waits { STEP_US } else { 1 << 40 };
        let mut duties = step_duties_every(&stage, Some(policy_every(NEVER)), period);
        duties.bounds.step = if matches!(above, Above::NoSuffix(_)) {
            6
        } else {
            16
        };
        // No step goes out by need ahead of the Publish, so none certifies the removal's block.
        duties.period_only = matches!(above, Above::Cut | Above::NoSuffix(_));
        duties.lane.inline_mut().defer();
        let (storage, store) = (stage.storage, stage.store.clone());
        if matches!(above, Above::Cut | Above::Bound) {
            storage.stray();
        }
        let budget = || WorkBudget::new(1 << 16);
        let claim = || storage.reserve(Some(8), Some(100), &mut budget());
        let (mut pins, mut upload, mut refused) = (Vec::new(), None, 0);
        let (mut removed, mut behind, mut asked) = (None, first, false);
        let (mut left, mut steps) = (Vec::<Left>::new(), Vec::new());
        let (mut dropped, mut until, mut log) = (None, 2_000_u32, (0, 0, false));
        let (mut turns, mut refusal, mut taken) = (0, None, None::<u64>);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turns += 1;
                let (stepping, seen) = (duties.stepping, published(&duties));
                let exit = duties.turn(owner, now);
                if behind && removed.is_some() && duties.stepping && !stepping {
                    steps.push(match duties.step_from {
                        _ if published(&duties) > seen => Due::Publish,
                        Some((_, true)) => Due::Ask,
                        _ => Due::Period,
                    });
                }
                if removed.is_some() && duties.lane.inline_mut().deferred().next().is_some() {
                    (duties.period_only, behind) = (false, true);
                }
                while duties.lane.inline_mut().release_deferred() {}
                if duties.open != Open::Opened {
                    return exit;
                }
                tick_fills(storage, now);
                let (head, durable, recorded, bound) = storage
                    .with_suffix(|log| (log.head(), log.durable(), log.recorded(), log.bound()))
                    .unwrap();
                log = (head, bound, duties.roll_due());
                let fills_to = |end: u64| {
                    if head < end
                        && durable == head
                        && matches!(storage.probe_append(nanos(now)), Some(Ok(_)))
                    {
                        storage.with_suffix(|log| log.seal()).unwrap();
                    }
                };
                let Some((block, slot, lent)) = removed else {
                    if above == Above::Bound {
                        fills_to(bound - 1);
                        let whole = (head, durable, recorded.certified, recorded.end)
                            == (bound - 1, head, head, bound);
                        if !whole || !idle(&duties) || duties.lane.outstanding() > 0 {
                            return exit;
                        }
                        duties.period_only = true;
                    }
                    while waits && let Ok(pin) = claim() {
                        pins.push(pin);
                    }
                    let mut reader = storage.register().unwrap();
                    let held = reader.lookup(&object_key(2), 4, &mut budget()).unwrap();
                    let slot = SlotIndex(held.id().slot_index());
                    drop(held);
                    let (_, lent) = storage.slot_state(slot).unwrap();
                    let gone = owner.invalidate(&object_key(2), 4, &mut budget());
                    assert!(gone.is_ok_and(|gone| gone.removed.is_some()));
                    let block = storage.with_suffix(|log| log.last_block()).unwrap();
                    removed = Some((block, slot, lent));
                    return exit;
                };
                let (cut, out) = match above {
                    Above::NoSuffix(out) => (recorded.end, out),
                    Above::Cut | Above::Bound | Above::FirstBlock => (block + 1, false),
                };
                if matches!(above, Above::NoSuffix(_)) && !asked {
                    fills_to(cut);
                    // The case takes the last block and sends no command for it, so it stays out.
                    if out && storage.with_suffix(|log| log.head()) == Ok(cut) && durable < cut {
                        let block = storage.with_suffix(|log| log.take(&mut [0; UNIT_LEN]));
                        taken = block.unwrap().or(taken);
                    }
                }
                if !first && !asked && (head, durable) == (cut, cut - u64::from(out)) {
                    duties.capture.as_mut().unwrap().publish_due = true;
                    asked = true;
                }
                if waits && behind && upload.is_none() {
                    upload = claim().ok();
                    refused += u32::from(upload.is_none());
                }
                let record = shard_record(&store);
                let session = owner.tenure().get();
                let own = (record.ancestry.as_slice().iter()).find(|own| own.session == session);
                if own.is_none() && dropped.is_none() {
                    dropped = Some((record.cut, durable));
                    until = turns + 400;
                }
                let (state, holder) = storage.slot_state(slot).unwrap();
                let back = state == SlotState::Free || holder != lent;
                let own = own.map(|own| own.certified);
                let turn = (record.cut, own, owner.certified_to(), back);
                if left.last() != Some(&turn) {
                    left.push(turn);
                }
                let ended = back && (!waits || upload.is_some());
                if !ended && turns >= until {
                    refusal = storage.probe_append(nanos(now)).and_then(Result::err);
                }
                if let Some(block) = taken.filter(|_| ended) {
                    storage.with_suffix(|log| log.written(block)).unwrap();
                }
                exit.or((ended || turns >= until).then_some(Exit::Stopped))
            },
        );
        Waited {
            exit: served.exit,
            block: removed.expect("the removal").0,
            left,
            steps,
            dropped,
            upload: (refused, upload.is_some()),
            log,
            refusal,
        }
    })
}

/// The removal of `above` stands in the tenure's first block, 23. Its slot comes back behind the one step that `due`
/// names, with an upload that waits for it and with none, over the turns `left`, and ahead of no end that the store
/// acknowledged.
fn returns_behind_one_step(above: Above, due: [Due; 2], left: &[Left]) {
    for (waits, due) in [(true, due[0]), (false, due[1])] {
        let seen = waited(above, waits);
        assert_eq!(
            (&seen.exit, seen.block, &seen.left[..], &seen.steps[..]),
            (&Exit::Stopped, 23, left, &[due][..]),
            "{above:?}, an upload waits: {waits}: {seen:?}"
        );
        assert!(
            (seen.upload.0 > 0, seen.upload.1) == (waits, waits),
            "{above:?}: an upload waited and took the slot that came back: {seen:?}"
        );
    }
}

/// The Publish at the cut 24 keeps the own suffix certified to 23. The step that its adoption makes due certifies the
/// durable prefix, 24. A volume that took the cut for its end gives the slot back a step early.
#[test]
fn a_slot_below_a_cut_above_the_own_certified_end_returns_behind_the_step_that_the_publish_makes_due()
 {
    returns_behind_one_step(
        Above::Cut,
        [Due::Publish; 2],
        &[
            (22, Some(23), 23, false),
            (24, Some(23), 23, false),
            (24, Some(24), 23, false),
            (24, Some(24), 24, false),
            (24, Some(24), 24, true),
        ],
    );
}

/// The Publish at the reserved end, 29, drops the own suffix. The step that its adoption makes due records the suffix
/// anew from the cut, certified to it, whether the journal's durable end equals the cut, so that the suffix recorded
/// anew holds no block, or the last block below the cut is still out.
#[test]
fn a_slot_below_a_cut_that_dropped_the_tenure_s_suffix_returns_behind_the_suffix_recorded_anew_from_the_cut()
 {
    for (out, durable) in [(false, 29), (true, 28)] {
        returns_behind_one_step(
            Above::NoSuffix(out),
            [Due::Publish; 2],
            &[
                (22, Some(23), 23, false),
                (29, None, 23, false),
                (29, Some(29), 23, false),
                (29, Some(29), 29, false),
                (29, Some(29), 29, true),
            ],
        );
        let dropped = waited(Above::NoSuffix(out), false).dropped;
        assert_eq!(dropped, Some((29, durable)), "the last block is out: {out}");
    }
}

/// No Publish runs. With an upload that waits the storage's ask makes the step due, and with none the step period does.
#[test]
fn a_slot_removed_in_a_warm_tenure_s_first_block_returns_behind_a_step_by_ask_or_by_the_period() {
    returns_behind_one_step(
        Above::FirstBlock,
        [Due::Ask, Due::Period],
        &[
            (22, Some(23), 23, false),
            (22, Some(24), 23, false),
            (22, Some(24), 24, false),
            (22, Some(24), 24, true),
        ],
    );
}

/// The removal stands in the last block below the bound, 44, and the Publish at the bound, 45, drops the own suffix. The
/// step behind it records nothing, since no block lies ahead of the bound, so the end that the store certified stays at
/// 44 and the slot waits. Its return could serve no upload of the tenure: the log refuses one record more, and a
/// publication needs one. A roll is due, and the close that it ends in returns the slot.
#[test]
fn a_slot_below_a_cut_at_the_tenure_s_bound_waits_on_while_the_log_takes_no_record_and_a_roll_is_due()
 {
    let seen = waited(Above::Bound, false);
    assert_eq!(
        (&seen.exit, seen.block, &seen.steps[..], seen.dropped),
        (&Exit::Stopped, 44, &[Due::Publish][..], Some((45, 45))),
        "premise: {seen:?}"
    );
    assert_eq!(
        (seen.left.last(), seen.log, seen.refusal),
        (
            Some(&(45, None, 44, false)),
            (45, 45, true),
            Some(SuffixRefusal::Exhausted)
        ),
        "{seen:?}"
    );
}
