//! The issuer's steps ahead of its scans, without hardware: which table ends its wait for the holder, how long
//! that wait lasts, the seeded wait between the Report that showed the holder holding and the issuer's Register,
//! and where the fence's two times and the medium's opening stand among those steps.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::json;

use super::super::issue::{Reports, reports_in};
use super::super::pace::Pace;
use super::super::reading::Word;
use super::super::session::{Inputs, pair};
use super::super::stamp::UNIT;
use super::fencing::{fenced, issued_after};
use super::{MS, PLAN, Rig};
use crate::failover::evidence::Registrant;
use crate::storage::ReservationCommand;
use crate::storage::gate_fixture::foreign;

/// The issuer fences only behind a Report that shows the holder's pair as the one holder with the issuer's own
/// row absent, and takes a Report every 10 ms until one does. The table reads, in turn: nobody holding; a third
/// pair holding; the holder's pair holding beside the issuer's stale row; and, from the fortieth millisecond,
/// the holder's pair holding alone. The four Reports ahead of that one are counted and not kept, the kept one
/// shows the holder alone, and the issuer's Register and its preempt of the holder's key follow it by the
/// seeded wait.
#[test]
fn the_issuer_waits_past_every_other_table_for_the_holders_pair_to_hold_alone() {
    let (rig, [_, issuer]) = Rig::new();
    let mut issuing = rig.side(2, 7, PLAN);
    let row = |pair, holder| Registrant {
        cntlid: 9,
        pair,
        holder,
    };
    let registry = Rc::clone(&rig.registry);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let mut registry = registry.borrow_mut();
        // The table is the script's until the issuer's Register, the first command that is no Report.
        if registry.log.iter().any(|command| !command.is_report()) {
            return;
        }
        let entries = match now / MS {
            0..10 => Vec::new(),
            10..20 => vec![row(foreign(), true)],
            20..40 => vec![row(pair(1), true), row(pair(2), false)],
            _ => vec![row(pair(1), true)],
        };
        registry.rtype = if entries.is_empty() { 0 } else { 2 };
        registry.entries = entries;
    });
    let (driver, trial) = fenced(&rig, &mut issuing, issuer, 0);
    assert!(
        driver.is_some(),
        "the issuer's idle table released its driver"
    );
    assert_eq!((trial.fault.as_deref(), trial.word()), (None, Word::Here));
    let [(step, shown, kept), (confirming, ..)] = trial.reports.as_slice() else {
        panic!("the Report that showed the holder holding, and the confirming Report");
    };
    assert_eq!(
        (*step, *shown, *confirming),
        ("holder-holds", 40 * MS, "confirming")
    );
    assert_eq!(kept.registrants, [row(pair(1), true)]);
    let waited = "4 Reports ahead of this one showed another table and are not kept";
    assert_eq!(trial.notes, [(40 * MS, waited.to_owned())]);
    // Five Reports, the Register, the preempt and the confirming Report are every command the issuer sent.
    let registry = rig.registry.borrow();
    let reports: Vec<bool> = registry
        .log
        .iter()
        .map(|command| command.is_report())
        .collect();
    assert_eq!(reports, [true, true, true, true, true, false, false, true]);
    let preempted = match &registry.log[6] {
        ReservationCommand::PreemptLineage(lineage) => Some(lineage.preempted()),
        _ => None,
    };
    assert_eq!(
        preempted,
        Some(pair(1).key),
        "the fence preempts the holder's key"
    );
    // The wait ends on the clock's first step at or behind its time, and the Register completes in that step.
    let fence = trial.fence.as_ref().expect("the fence was sent");
    let registered = (40 * MS + issuing.inputs.wait(0)).div_ceil(MS) * MS;
    assert_eq!(fence.start, registered);
}

/// An issuer that no holder comes to waits the window and a minute and no longer. Its Reports, one every 10 ms,
/// each show nobody holding: the first one taken behind the window and a minute ends the wait, the trial fails
/// with that Report kept whole as its only one, and the issuer has sent Reports alone, neither a Register nor a
/// fence. Behind its first trial the issuer waits the margin of its word longer, since the holder takes the
/// reservation back only behind that word: on a margin of two seconds its trial 1 fails two seconds later.
#[test]
fn an_issuer_no_holder_comes_to_fails_at_the_window_and_a_minute_with_its_last_report_kept() {
    let (rig, [_, issuer]) = Rig::new();
    let mut issuing = rig.side(2, 7, PLAN);
    issuing.inputs.word = 2_000 * MS;
    let (driver, trial) = fenced(&rig, &mut issuing, issuer, 0);
    assert!(driver.is_some(), "the idle table released its driver");
    assert_eq!(
        trial.fault.as_deref(),
        Some("no Report showed the holder's pair holding with the issuer's row absent")
    );
    let [(step, at, last)] = trial.reports.as_slice() else {
        panic!("the last Report alone is kept: {:?}", trial.reports);
    };
    let patience = PLAN.0 + 60_000 * MS;
    assert_eq!((*step, *at), ("waited", patience + 10 * MS));
    assert!(last.registrants.is_empty(), "{last:?}");
    assert_eq!(rig.pace.now(), patience + 10 * MS);
    assert!(trial.fence.is_none() && trial.scans.is_none());
    assert_eq!(trial.word(), Word::Failure);
    let started = rig.pace.now();
    let (_, later) = fenced(&rig, &mut issuing, driver.unwrap(), 1);
    let waited = later
        .reports
        .last()
        .map(|(step, at, _)| (*step, *at - started));
    assert_eq!(waited, Some(("waited", patience + 2_010 * MS)));
    let registry = rig.registry.borrow();
    assert!(
        registry.log.iter().all(|command| command.is_report()),
        "the issuer sent Reports alone"
    );
    assert!(registry.admissions.is_empty() && registry.medium == 0);
}

/// The issuer's fence stands behind its seeded wait and its Register, and its medium opens behind its confirming
/// Report. The doubles deliver the issuer's first Report at once, its Register on its second turn and its
/// preempt on its third. The Register is sent on the clock's first step at or behind the seeded wait from the
/// Report that showed the holder holding; the fence's start is read two milliseconds later, behind the
/// Register's end, and its end three milliseconds behind its start. The record holds both times as the trial
/// does. The issuer opens its medium once, behind its confirming Report, the eighth command the two hosts sent,
/// with no read submitted ahead of it.
#[test]
fn the_issuers_fence_follows_its_seeded_wait_and_its_register_and_its_medium_the_confirming_report()
{
    let issued = issued_after(PLAN, |rig| {
        rig.registry.borrow_mut().budget = Some(1);
        let (registry, mut turns) = (Rc::clone(&rig.registry), [0, 0]);
        *rig.pace.script.borrow_mut() = Box::new(move |_| {
            let mut registry = registry.borrow_mut();
            if registry.budget != Some(0) {
                return;
            }
            // The Register is the sixth command the two hosts sent and the preempt the seventh.
            match registry.log.len() {
                6 => {
                    turns[0] += 1;
                    if turns[0] == 2 {
                        registry.budget = Some(1);
                    }
                }
                7 => {
                    turns[1] += 1;
                    if turns[1] == 3 {
                        registry.budget = None;
                    }
                }
                _ => {}
            }
        });
    });
    let trial = &issued.trial;
    // The case takes no closing scan, so its counted trial stands unclosed and its run holds no answer.
    assert_eq!((trial.word(), issued.clean), (Word::Here, false));
    assert!(
        (1_000 * MS..=3_000 * MS).contains(&issued.wait),
        "a wait of {} ns",
        issued.wait
    );
    let (step, shown, _) = &trial.reports[0];
    let registered = (*shown + issued.wait).div_ceil(MS) * MS;
    let fence = trial.fence.as_ref().expect("the fence was sent");
    assert_eq!(
        (*step, fence.start, fence.end),
        ("holder-holds", registered + 2 * MS, registered + 5 * MS)
    );
    let recorded = &issued.record[1]["fence"];
    assert_eq!(
        (&recorded["start"], &recorded["end"]),
        (&json!(fence.start), &json!(fence.end))
    );
    // The holder's admission behind its four commands, then the issuer's behind the eighth.
    assert_eq!(issued.admissions, [(4, false), (8, false)]);
}

/// The count of the issuer's waiting Reports is as wide as its widest wait. Behind its first trial the issuer
/// waits the window, a minute and the word's margin for the holder's pair to hold, with a Report every 10 ms. At
/// the widest window and margin the inputs admit, 63 bits of nanoseconds each, that wait fills the side's clock
/// and takes more Reports than 32 bits count, and the count's type holds their number whole. No loop runs: the
/// case reads the wait and its Reports as the issuer's step computes them, beside the default plan's.
#[test]
fn the_count_of_waiting_reports_holds_the_reports_of_the_widest_wait() {
    let of = |window: u64, word: u64| Inputs {
        record: PathBuf::new(),
        region: u64::from(UNIT),
        seed: 7,
        region_bytes: u64::from(UNIT),
        trials: 2,
        window,
        interval: PLAN.1,
        word,
        controls: 0,
    };
    let default = of(120_000 * MS, 60_000 * MS);
    let waits = (default.holder_wait(0), default.holder_wait(1));
    assert_eq!(waits, (180_000 * MS, 240_000 * MS));
    assert_eq!(reports_in(waits.1), 24_002);
    let widest = of(u64::MAX / 2, u64::MAX / 2);
    let wait = widest.holder_wait(1);
    assert_eq!(wait, u64::MAX, "the widest wait fills the side's clock");
    let most: Reports = reports_in(wait);
    assert_eq!(u128::from(most), u128::from(wait) / u128::from(10 * MS) + 2);
    assert!(
        u128::from(most) > u128::from(u32::MAX),
        "{most} Reports fit 32 bits"
    );
}

/// The seeded wait lies between 1.0 and 3.0 seconds and is a function of the run's seed and the trial. Over 64
/// seeds and 64 trials every wait lies in that range, and the waits come within a tenth of a second of both of
/// its ends. The trials of one seed each wait a time of their own, two seeds' first trials differ, and a seed
/// and a trial give the same wait whenever they are read.
#[test]
fn the_seeded_wait_lies_between_one_and_three_seconds_and_differs_by_seed_and_by_trial() {
    let of = |seed: u64| Inputs {
        record: PathBuf::new(),
        region: u64::from(UNIT),
        seed,
        region_bytes: u64::from(UNIT),
        trials: 64,
        window: PLAN.0,
        interval: PLAN.1,
        word: 60_000 * MS,
        controls: 0,
    };
    let waits = |seed: u64| -> Vec<u64> { (0..64).map(|trial| of(seed).wait(trial)).collect() };
    // Seeds that differ above a trial's bits, so no two of the 4,096 waits share their seed's mix.
    let all: Vec<u64> = (0..64).flat_map(|seed: u64| waits(seed << 8)).collect();
    let range = 1_000 * MS..=3_000 * MS;
    assert!(all.iter().all(|wait| range.contains(wait)), "{all:?}");
    let (least, most) = (all.iter().min().unwrap(), all.iter().max().unwrap());
    assert!(
        *least < 1_100 * MS && *most > 2_900 * MS,
        "{least} to {most}"
    );
    let distinct: BTreeSet<u64> = waits(7).into_iter().collect();
    assert_eq!(
        distinct.len(),
        64,
        "each trial of a seed waits its own time"
    );
    assert_ne!(of(7).wait(0), of(8).wait(0));
    assert_eq!(waits(7), waits(7));
}
