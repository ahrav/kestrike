//! Retiring more slots than the pool holds requires slot reuse.

use super::*;
use crate::storage::{SlotPartition, SuffixShort};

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
        "FILLs waited on {} turns for the certain end to pass a removal, and {} went on behind it",
        maintained.waits,
        maintained.went_on
    );
}
