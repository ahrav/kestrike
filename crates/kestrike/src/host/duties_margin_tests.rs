use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::Open;
use super::capture::nanos;
use super::capture_tests::shard_record;
use super::step_tests::{step_duties, tick_fills, wide};
use crate::host::Exit;
use crate::host::serve::loop_tests::staged_over;
use crate::host::serve::tests::warm_volume_certified;
use crate::storage::SuffixRefusal;
use crate::storage::checkpoint::{SuffixBounds, SuffixDue};

const OPENING_TURNS: u32 = 400;

const PROBES_PAST_THE_FIFTH_BLOCK: usize = 40;

const OFFERS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Offer {
    head: u64,
    reserved_end: u64,
    extension_needed: bool,
    handoff_sampled: bool,
    /// The inline lane runs each step in its submission turn, and the duties adopt its completion on a later turn, so
    /// a step counts from the turn that submits it.
    steps_run: u64,
    refusal: Option<SuffixRefusal>,
}

fn offered(
    under: SuffixBounds,
    probes: usize,
    (on_every_idle_turn, periodic): (bool, bool),
) -> (Vec<Offer>, (Option<bool>, bool)) {
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.rounds.write_once(&crate::storage::warm_sim::layout());
        let mut duties = step_duties(&stage, None);
        duties.bounds = under;
        duties.period_only = periodic;
        let storage = stage.storage;
        let ended = Cell::new(false);
        let (mut offers, mut steps_run) = (Vec::new(), 0);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let (was_stepping, at) = (duties.stepping, duties.step_at);
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened || ended.get() {
                    return exit;
                }
                tick_fills(storage, now);
                let adopted = was_stepping && (!duties.stepping || duties.step_at != at);
                let submitted = duties.stepping && (!was_stepping || duties.step_at != at);
                steps_run += u64::from(submitted);
                let (idle, head, reserved_end, extension_needed) = storage
                    .with_suffix(|log| {
                        let needed = log.needs_extension(under.margin);
                        (log.idle(), log.head(), log.recorded().end, needed)
                    })
                    .expect("the capture mutex is free on the owner thread");
                if !idle || !(adopted || on_every_idle_turn) {
                    return exit;
                }
                let handoff_sampled = duties.suffix_due().is_some_and(|due| due.handoff);
                if !offers.is_empty() {
                    for _ in 0..probes {
                        let probe = storage.probe_append(nanos(now));
                        assert!(matches!(probe, Some(Ok(_))), "head {head}: {probe:?}");
                    }
                }
                let refusal = storage
                    .probe_widest(nanos(now))
                    .expect("the capture mutex is free on the owner thread")
                    .err();
                offers.push(Offer {
                    head,
                    reserved_end,
                    extension_needed,
                    handoff_sampled,
                    steps_run,
                    refusal,
                });
                let exhausted = refusal == Some(SuffixRefusal::Exhausted);
                ended.set(exhausted || offers.len() >= OFFERS);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let due = duties.suffix_due().map(|due: SuffixDue| due.handoff);
        (offers, (due, duties.roll_due()))
    })
}

#[test]
fn at_a_margin_of_the_widest_span_an_adopted_step_samples_the_handoff_due_ahead_of_the_exhausted_append()
 {
    assert_eq!(wide().admitted(), Ok(()));
    assert_eq!(wide().margin, 5);
    let (offers, due) = offered(wide(), PROBES_PAST_THE_FIFTH_BLOCK, (false, false));
    let offers: Vec<_> = offers
        .iter()
        .map(|offer| (offer.head, offer.refusal, offer.handoff_sampled))
        .collect();
    assert_eq!(
        offers,
        [
            (23, None, false),
            (28, None, false),
            (34, None, false),
            (40, Some(SuffixRefusal::Exhausted), true),
        ],
        "each offer's head, its refusal and the handoff signal sampled ahead of it"
    );
    assert_eq!(due, (Some(true), true));
}

#[test]
fn at_a_step_one_block_past_the_widest_span_one_adopted_step_admits_each_record_refused_reserved() {
    let under = SuffixBounds {
        step: 6,
        margin: 5,
        ..wide()
    };
    assert_eq!(under.admitted(), Ok(()));
    let (part_full, _) = offered(under, PROBES_PAST_THE_FIFTH_BLOCK, (false, false));
    let part_full: Vec<_> = part_full
        .iter()
        .map(|offer| (offer.head, offer.reserved_end, offer.refusal))
        .collect();
    assert_eq!(
        part_full,
        [
            (23, 29, None),
            (28, 34, None),
            (34, 40, None),
            (40, 44, Some(SuffixRefusal::Exhausted)),
        ],
        "behind a part-full open block: each offer's head, the reserved end and its refusal"
    );
    let (offers, _) = offered(under, 0, (true, true));
    let (last, earlier) = offers.split_last().expect("the tenure took an offer");
    assert_eq!(
        (last.head, last.refusal),
        (43, Some(SuffixRefusal::Exhausted))
    );
    let landed: Vec<_> = earlier
        .iter()
        .filter(|offer| offer.refusal.is_none())
        .map(|offer| (offer.head, offer.reserved_end))
        .collect();
    assert_eq!(landed, [(23, 29), (28, 34), (33, 39), (38, 44)]);
    let refused: Vec<_> = earlier
        .iter()
        .filter(|offer| offer.refusal.is_some())
        .collect();
    assert!(!refused.is_empty(), "no offer fell between two steps");
    for offer in refused {
        assert_eq!(offer.refusal, Some(SuffixRefusal::Reserved), "{offer:?}");
        assert!(offer.extension_needed, "{offer:?}");
        let admitted = earlier
            .iter()
            .find(|later| later.head == offer.head && later.refusal.is_none())
            .unwrap_or_else(|| panic!("no offer landed at the head of {offer:?}"));
        assert!(
            admitted.steps_run <= offer.steps_run + 1,
            "{offer:?} landed behind more than one step: {admitted:?}"
        );
    }
    let (by_need, _) = offered(under, 0, (true, false));
    let (last, earlier) = by_need.split_last().expect("the tenure took an offer");
    assert_eq!(last.refusal, Some(SuffixRefusal::Exhausted), "{last:?}");
    let refused: Vec<_> = earlier
        .iter()
        .filter(|offer| offer.refusal.is_some())
        .collect();
    assert!(
        refused.is_empty(),
        "an offer was refused under duties that step by need: {refused:?}"
    );
    assert!(earlier.len() >= 4, "{earlier:?}");
}

#[test]
fn a_margin_that_reaches_the_delta_region_stops_the_open_and_one_block_less_reads_no_handoff_on_an_empty_log()
 {
    let region = crate::storage::warm_sim::region();
    for (margin, opens) in [(region - 1, true), (region, false), (region + 1, false)] {
        let under = SuffixBounds { margin, ..wide() };
        assert_eq!(under.admitted(), Ok(()), "margin {margin}");
        staged_over(warm_volume_certified(0), |mut stage| {
            let mut duties = step_duties(&stage, None);
            duties.bounds = under;
            let storage = stage.storage;
            let before = shard_record(&stage.store);
            let (session, ended) = (Cell::new(0), Cell::new(false));
            let (mut turns, mut steps) = (0, 0);
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if ended.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    session.set(owner.tenure().get());
                    let (was_stepping, at) = (duties.stepping, duties.step_at);
                    let exit = duties.turn(owner, now);
                    let adopted = was_stepping && (!duties.stepping || duties.step_at != at);
                    steps += u32::from(adopted);
                    turns += 1;
                    ended.set(turns >= OPENING_TURNS);
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped, "margin {margin}");
            let after = shard_record(&stage.store);
            let reserved =
                (after.ancestry.as_slice().iter()).any(|suffix| suffix.session == session.get());
            if opens {
                assert_eq!(duties.open(), Open::Opened, "margin {margin}");
                assert!(reserved && steps > 0, "margin {margin}: {steps} steps");
                let empty = storage.with_suffix(|log| log.head() == log.recorded().start);
                assert_eq!(
                    empty.ok(),
                    Some(true),
                    "margin {margin}: the log took a record"
                );
                let handoff = duties.suffix_due().map(|due: SuffixDue| due.handoff);
                let read = (handoff, duties.roll_due());
                assert_eq!(read, (Some(false), false), "margin {margin}");
            } else {
                assert_eq!(duties.open(), Open::Stopped, "margin {margin}");
                assert_eq!(
                    after, before,
                    "margin {margin}: the tenure wrote its record"
                );
                assert!(
                    !reserved,
                    "margin {margin}: a suffix of the tenure is recorded"
                );
            }
        });
    }
}
