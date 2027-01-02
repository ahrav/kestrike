use std::path::Path;

use super::SoakFailure;
use super::bound::soak_status;
use super::shared_store_tests::{formatted, refused, run, run_as, scratch};
use super::store::tests::remove;
use crate::failover::records::Reach;
use crate::storage::gate_fixture::{Control, foreign, own};
use crate::storage::{GateRefusal, GateStep, MetadataOutcome};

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
                assert_eq!(run.failure, refused(MetadataOutcome::OtherDevice), "{case}");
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

/// The sentences of `act` that order a run, or a step with a run behind it, with a part of the condition missing ahead
/// of the order. The three parts are the words of the runbook's item "What the run leaves on the volume".
fn unguarded(act: &str) -> Vec<&str> {
    const ORDERS: [&str; 6] = [
        "run the soak",
        "run again",
        "start one soak",
        "restore whole",
        "Restore the soak-store",
        "zero it",
    ];
    const SHOWN: [&str; 3] = [
        "the volume is still given to this soak",
        "no other owner of it runs or may start",
        "its registrants, read first, are none or this run's pair alone",
    ];
    (act.split(". "))
        .filter(|sentence| {
            let order = (ORDERS.iter().filter_map(|order| sentence.find(order))).min();
            order.is_some_and(|at| !SHOWN.iter().all(|thing| sentence[..at].contains(thing)))
        })
        .collect()
}

#[test]
fn the_act_behind_a_refused_store_orders_no_run_ahead_of_its_condition_and_none_of_the_other_directory()
 {
    let (device, table, first_state, mut first, _) = formatted("second-store-act-first", 1);
    let (second_state, mut second) = scratch("second-store-act-second");
    end_first_registration(&table);
    let behind = run_as(&mut second, &device, &table, (foreign(), 11));
    assert_eq!(behind.failure, refused(MetadataOutcome::OtherDevice));
    let act = |failure| {
        let ended = Ok(Some((failure, Reach::Shared, None)));
        let (status, lines) = soak_status(ended, Path::new("/receipt"));
        assert_eq!(status, 1);
        let lines = lines.unwrap();
        let (_, act) = lines.split_once("kestrike-soak: remedy: ").unwrap();
        act.to_owned()
    };
    let told = act(behind.failure.unwrap());
    assert_eq!(unguarded(&told), [""; 0]);
    // Each act stands once, and the rest of the text starts, restores, binds and zeroes nothing.
    const ACTS: [&str; 6] = [
        "restore whole",
        "start one soak from this same state directory",
        "start nothing and escalate",
        "start no run under that directory, and escalate",
        "bind a replacement volume into a new state directory",
        "so start neither and name both in the escalation",
    ];
    let mut rest = told.clone();
    for act in ACTS {
        assert_eq!(told.matches(act).count(), 1, "{act}: {told}");
        rest = rest.replace(act, "");
    }
    for act in [
        "run the ",
        "run again",
        "start ",
        "restore the",
        "bind a",
        "zero",
    ] {
        assert!(!rest.contains(act), "{act}: {rest}");
    }
    let help = include_str!("../../help/kestrike-soak.txt").split_whitespace();
    let adopted = "only ahead of any refusal `OtherDevice`, and only where the three things are shown with the right one's pair as the one registrant there may be, run the right one first under this build";
    assert!(help.collect::<Vec<_>>().join(" ").contains(adopted));
    for part in [
        "with no run, bind or owner at work on the state directory, restore whole",
        "and, only once the first `sync -f` on that soak-store has exited 0, since a later 0 on the same copy shows nothing, start one soak from this same state directory",
        "Where one of the three cannot be shown, start nothing and escalate",
        "start no run under that directory, and escalate",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
    for outcome in [
        MetadataOutcome::StaleSession,
        MetadataOutcome::FormatMismatch,
    ] {
        let told = act(SoakFailure::Metadata { outcome });
        assert_eq!(unguarded(&told), [""; 0], "{outcome:?}");
    }
    // No condition makes the other directory's run safe: the refused run's pair holds the reservation, that run's
    // Acquire is refused, and a second registration stays.
    let rows = || Vec::from_iter((table.borrow().entries.iter()).map(|row| (row.pair, row.holder)));
    assert_eq!(rows(), [(foreign(), true)], "what the refused run left");
    let other = run(&mut first, &device, &table);
    let conflict = MetadataOutcome::Unfenced(GateRefusal::CommandFailed(GateStep::Acquire));
    assert_eq!(other.failure, refused(conflict));
    assert_eq!(rows(), [(foreign(), true), (own(), false)]);
    drop((first, second));
    remove(&first_state);
    remove(&second_state);
}
