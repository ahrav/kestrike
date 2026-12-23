use std::cell::Cell;
use std::num::NonZeroU64;
use std::sync::atomic::Ordering;

use super::capture::nanos;
use super::capture_tests::{CaptureDuties, shard_record};
use super::step_tests::{STEP_US, tick_fills, wide};
use super::tests::records;
use super::{Duties, Open};
use crate::host::lane::Lane;
use crate::host::serve::loop_tests::{Stage, staged_over};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, HostGate};
use crate::storage::SuffixRefusal;
use crate::storage::checkpoint::{BoundsRefusal, SuffixBounds, SuffixDue};
use crate::storage::store::Client;
use crate::storage::store::sim::MemLog;

fn duties_under<'w>(stage: &Stage<'w>, bounds: SuffixBounds) -> CaptureDuties<'w> {
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records(),
        None,
        bounds,
        super::tests::periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
    )
}

const OPENING_TURNS: u32 = 400;

#[test]
fn a_margin_one_block_below_the_widest_span_stops_the_open_with_no_reservation_written() {
    let refusal = BoundsRefusal::Margin { margin: 4, span: 5 };
    for (margin, refused) in [(4, Some(refusal)), (5, None)] {
        let under = SuffixBounds { margin, ..wide() };
        assert_eq!(under.admitted().err(), refused, "margin {margin}");
        staged_over(warm_volume_certified(0), |mut stage| {
            let mut duties = duties_under(&stage, under);
            let before = shard_record(&stage.store);
            let (session, ended) = (Cell::new(0), Cell::new(false));
            let mut turns = 0;
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if ended.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    session.set(owner.tenure().get());
                    let exit = duties.turn(owner, now);
                    turns += 1;
                    ended.set(turns >= OPENING_TURNS);
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped, "margin {margin}");
            let after = shard_record(&stage.store);
            let reserved =
                (after.ancestry.as_slice().iter()).any(|suffix| suffix.session == session.get());
            match refused {
                Some(_) => {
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
                None => {
                    assert_eq!(duties.open(), Open::Opened, "margin {margin}");
                    assert!(
                        reserved,
                        "margin {margin}: no suffix of the tenure is recorded"
                    );
                }
            }
        });
    }
}

const PROBES_PAST_THE_FIFTH_BLOCK: usize = 40;

#[test]
fn at_a_margin_of_the_widest_span_the_handoff_is_due_ahead_of_the_first_exhausted_append() {
    assert_eq!(wide().admitted(), Ok(()));
    assert_eq!(wide().margin, 5);
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = duties_under(&stage, wide());
        let storage = stage.storage;
        let ended = Cell::new(false);
        let mut offers = Vec::new();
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
                let (idle, head) = storage
                    .with_suffix(|log| (log.idle(), log.head()))
                    .expect("the capture mutex is free on the owner thread");
                if !(adopted && idle) {
                    return exit;
                }
                let due = duties
                    .suffix_due()
                    .expect("the adopted step sampled the log");
                if !offers.is_empty() {
                    for _ in 0..PROBES_PAST_THE_FIFTH_BLOCK {
                        let probe = storage.probe_append(nanos(now));
                        assert!(matches!(probe, Some(Ok(_))), "head {head}: {probe:?}");
                    }
                }
                let answer = storage
                    .probe_widest(nanos(now))
                    .expect("the capture mutex is free on the owner thread");
                ended.set(answer.is_err());
                offers.push((head, answer.err(), due.handoff));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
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
        let due = duties.suffix_due().map(|due: SuffixDue| due.handoff);
        assert_eq!((due, duties.roll_due()), (Some(true), true));
    });
}

#[test]
fn a_margin_that_reaches_the_delta_region_stops_the_open_and_one_block_less_reads_no_handoff_on_an_empty_log()
 {
    let region = crate::storage::warm_sim::region();
    for (margin, opens) in [(region - 1, true), (region, false), (region + 1, false)] {
        let under = SuffixBounds { margin, ..wide() };
        assert_eq!(under.admitted(), Ok(()), "margin {margin}");
        staged_over(warm_volume_certified(0), |mut stage| {
            let mut duties = duties_under(&stage, under);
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
