use super::SoakFailure;
use super::shared_store_tests::{formatted, run, run_as, scratch};
use super::store::tests::remove;
use crate::storage::MetadataOutcome::{OtherDevice, StaleSession};
use crate::storage::gate_fixture::{Control, foreign, own};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Second {
    SamePair,
    OtherPairBehindTheEnd,
}

fn end_first_registration(table: &Control) {
    let mut registry = table.borrow_mut();
    let own = own().exhid;
    let held = (registry.entries.iter()).any(|entry| entry.holder && entry.pair.exhid == own);
    registry.entries.retain(|entry| entry.pair.exhid != own);
    if held {
        registry.rtype = 0;
    }
}

#[test]
fn a_second_store_over_a_shared_volume_is_refused_at_every_run_with_no_device_write() {
    for scene in [Second::SamePair, Second::OtherPairBehindTheEnd] {
        for first_runs in [1, 2, 3, 5] {
            let name = format!("second-store-{scene:?}-{first_runs}").to_lowercase();
            let (device, table, first_state, mut first, format) =
                formatted(&format!("{name}-first"), first_runs);
            let (second_state, mut second) = scratch(&format!("{name}-second"));
            let pair = match scene {
                Second::SamePair => (own(), 10),
                Second::OtherPairBehindTheEnd => {
                    end_first_registration(&table);
                    (foreign(), 11)
                }
            };
            let before = device.borrow().clone();
            for at in 0..4 * first_runs + 4 {
                let run = run_as(&mut second, &device, &table, pair);
                let case = format!("{scene:?} after {first_runs} runs, run {at}: {run:?}");
                let refused = matches!(
                    run.failure,
                    Some(SoakFailure::Metadata {
                        outcome: StaleSession | OtherDevice
                    })
                );
                assert!(refused, "{case}");
                assert_eq!(run.writes, 0, "{case}");
            }
            assert!(*device.borrow() == before, "{scene:?} {first_runs}");
            if scene == Second::SamePair {
                let again = run(&mut first, &device, &table);
                assert_eq!(again.failure, None, "{again:?}");
                assert_eq!(again.format, Some(format), "{again:?}");
            }
            drop((first, second));
            remove(&first_state);
            remove(&second_state);
        }
    }
}
