//! Retiring more slots than the pool holds requires slot reuse.

use super::*;
use crate::storage::SlotPartition;
use crate::storage::warm_sim::caller_never_maintains;

const POOL_SLOTS: u32 = 64;

const RETIREMENTS: u32 = 3 * POOL_SLOTS;

const TURNS: u64 = 15_000;

struct Churned {
    exit: Exit,
    /// The fixture counts published FILLs and `FillPublishError::History` refusals as retirements.
    retirements: u32,
    most_retired: usize,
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
        let mut churn = Churn::new();
        let (mut most_retired, mut turns) = (0, 0u64);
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
                churn.step(owner, storage, now);
                most_retired = most_retired.max(slots().retired);
                turns += 1;
                let retirements = churn.published + churn.refused.len() as u32;
                ended.set(retirements >= RETIREMENTS || turns >= TURNS);
                exit
            },
        );
        assert!(
            (churn.refused.iter()).all(|refused| *refused == FillPublishError::History),
            "{:?}",
            churn.refused
        );
        Churned {
            exit: served.exit,
            retirements: churn.published + churn.refused.len() as u32,
            most_retired,
            last: slots(),
        }
    })
}

#[test]
fn a_tenure_under_fill_load_returns_each_retired_slot_and_one_that_is_never_maintained_runs_out_of_slots()
 {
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
    let idle = {
        let _never = caller_never_maintains("this arm shows the pool running out of slots");
        churned()
    };
    assert_eq!(idle.exit, Exit::Stopped);
    assert!(
        idle.retirements < POOL_SLOTS && idle.last.free == 0,
        "{} retirements, {:?}",
        idle.retirements,
        idle.last
    );
    assert_eq!(idle.last.retired, idle.most_retired, "{:?}", idle.last);
}
